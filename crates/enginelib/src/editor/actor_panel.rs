// The Actor window: moves, turns and scales a live actor the game placed from a map file, and saves the changes into a
// mod's copy of that map file.

use std::collections::BTreeMap;

use dear_imgui_rs::Ui;

use super::backend::{self, MapEntry, Transform};
use super::bcett;
use super::formats::byml::Byml;
use super::output::ModBuilder;

/// An actor the window has shown: where it was then, where the mod has it, and where it is now.
struct Edit {
    label: String,
    entry: Option<MapEntry>,
    original: Transform,
    saved: Transform,
    now: Transform,
}

#[derive(Default)]
pub struct ActorPanel {
    /// The shown actor: its object id and its map entry's hash.
    shown: Option<(u64, u64)>,
    /// By entry hash.
    edits: BTreeMap<u64, Edit>,
    status: String,
}

impl ActorPanel {
    /// Show the placed actor `id`; nothing if it is something else.
    pub fn show(&mut self, id: u64, label: &str) {
        let Some(actor) = backend::with(|b| b.placed_actor(id)).flatten() else {
            return;
        };
        let t = actor.transform;
        self.edits.entry(actor.hash).or_insert_with(|| Edit {
            label: label.to_string(),
            entry: backend::with(|b| b.map_entry(actor.hash)).flatten(),
            original: t,
            saved: t,
            now: t,
        });
        self.shown = Some((id, actor.hash));
        self.status.clear();
    }

    pub fn draw(&mut self, ui: &Ui, staged: &mut ModBuilder, mod_name: &str) {
        let Some((id, hash)) = self.shown else {
            ui.text_disabled("Select an actor in the Inspector.");
            return;
        };
        let Some(edit) = self.edits.get_mut(&hash) else { return };
        let actor = backend::with(|b| b.placed_actor(id)).flatten().filter(|a| a.hash == hash);
        ui.text(&edit.label);
        ui.text_disabled(format!("Map file  {}", edit.entry.as_ref().map_or("not found", |e| e.file.as_str())));
        match &actor {
            None => ui.text_disabled("Its map file is not loaded now."),
            Some(a) if !a.spawned => ui.text_disabled("Not spawned now: changes show when it spawns."),
            _ => {}
        }
        ui.separator();
        {
            let _off = ui.begin_disabled_with_cond(actor.is_none());
            let _width = ui.push_item_width(-90.0);
            let t = &mut edit.now;
            let mut degrees = t.rotation.map(f32::to_degrees);
            let mut changed = ui.drag_config("Translate").speed(0.05).build_array(ui, &mut t.position);
            if ui.drag_config("Rotate").speed(0.5).build_array(ui, &mut degrees) {
                t.rotation = degrees.map(f32::to_radians);
                changed = true;
            }
            changed |= ui.drag_config("Scale").speed(0.01).range(0.01, 100.0).build_array(ui, &mut t.scale);
            t.scale = t.scale.map(|s| s.max(0.01));
            if ui.button("Reset to original") {
                *t = edit.original;
                changed = true;
            }
            if changed {
                let t = *t;
                backend::with(|b| b.set_transform(id, hash, t));
            }
        }
        ui.same_line();
        let edited = self.edits.values().filter(|e| e.now != e.saved).count();
        if ui.button(format!("Save to mod ({edited})")) {
            self.status = match self.save(staged, mod_name) {
                Ok(s) => s,
                Err(e) => format!("Not saved: {e}"),
            };
        }
        if !self.status.is_empty() {
            ui.text_wrapped(&self.status);
        }
    }

    /// Writes the placements changed since the last save into the mod's copies of their map files.
    fn save(&mut self, staged: &mut ModBuilder, mod_name: &str) -> Result<String, String> {
        let dir = ModBuilder::dir(mod_name).ok_or("no mod directory is configured for this game")?;
        let mut files: BTreeMap<&str, Vec<(u64, &Edit)>> = BTreeMap::new();
        for (&hash, edit) in self.edits.iter().filter(|(_, e)| e.now != e.saved) {
            let entry = edit.entry.as_ref().ok_or_else(|| format!("the map file of {} was not found", edit.label))?;
            if !entry.in_world {
                return Err(format!("{} is in a map file that is itself placed somewhere", edit.label));
            }
            files.entry(&entry.file).or_default().push((hash, edit));
        }
        if files.is_empty() {
            return Err("nothing was changed".to_string());
        }
        let pack = staged.base(mod_name, "Pack/ZsDic.pack.zs").ok_or("Pack/ZsDic.pack.zs not found")?;
        let table = super::ui::find_restbl().ok_or("the resource size table was not found")?;
        let mut out = ModBuilder::default();
        let mut count = 0;
        for (file, edits) in files {
            let rel = format!("{file}.zs");
            let bytes = staged.base(mod_name, &rel).ok_or_else(|| format!("{rel} not found"))?;
            let mut doc = bcett::load(&bytes, &pack, "bcett.byml.zsdic")?;
            for (hash, edit) in edits {
                apply(&mut doc, hash, edit).ok_or_else(|| format!("{} is not in {rel}", edit.label))?;
                count += 1;
            }
            let table_in_mod = format!("romfs/{table}");
            let sizes = out.get(&table_in_mod).map(<[u8]>::to_vec).or_else(|| staged.base(mod_name, &table));
            let sizes = sizes.ok_or_else(|| format!("{table} not found"))?;
            bcett::export_mod(&mut out, &doc, &rel, file, &pack, &table, &sizes)?;
        }
        out.add_to(&dir)?;
        let paths: Vec<String> = out.paths().map(str::to_string).collect();
        for p in paths {
            if let Some(bytes) = out.get(&p) {
                staged.set(p.clone(), bytes.to_vec());
            }
        }
        for edit in self.edits.values_mut() {
            edit.saved = edit.now;
        }
        Ok(format!("{count} saved to {}. Loads when the game is started again.", dir.display()))
    }
}

/// Sets what `edit` changed in the map file's entry `hash`.
fn apply(doc: &mut Byml, hash: u64, edit: &Edit) -> Option<()> {
    let Byml::Dict(root) = doc else { return None };
    let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return None };
    let entry = actors.iter_mut().find_map(|a| match a {
        Byml::Dict(d) if d.get("Hash").and_then(super::ui::byml_u64) == Some(hash) => Some(d),
        _ => None,
    })?;
    let (old, new) = (&edit.saved, &edit.now);
    for (key, old, new) in [
        ("Translate", old.position, new.position),
        ("Rotate", old.rotation, new.rotation),
        ("Scale", old.scale, new.scale),
    ] {
        if old != new {
            entry.insert(key.to_string(), Byml::Array(new.map(Byml::F32).to_vec()));
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reset after a save is a change to save: the entry goes back.
    #[test]
    fn a_reset_is_saved_too() {
        let at = |x| Transform { position: [x, 0.0, 0.0], rotation: [0.0; 3], scale: [1.0; 3] };
        let mut entry = BTreeMap::new();
        entry.insert("Hash".to_string(), Byml::U64(7));
        let mut root = BTreeMap::new();
        root.insert("Actors".to_string(), Byml::Array(vec![Byml::Dict(entry)]));
        let mut doc = Byml::Dict(root);
        let x = |doc: &Byml| doc.get("Actors").unwrap().as_array().unwrap()[0].get("Translate").unwrap().as_array().unwrap()[0].as_f32();
        let mut edit = Edit { label: String::new(), entry: None, original: at(1.0), saved: at(1.0), now: at(5.0) };
        apply(&mut doc, 7, &edit).unwrap();
        assert_eq!(x(&doc), Some(5.0));
        (edit.saved, edit.now) = (edit.now, edit.original);
        apply(&mut doc, 7, &edit).unwrap();
        assert_eq!(x(&doc), Some(1.0));
        assert!(doc.get("Actors").unwrap().as_array().unwrap()[0].get("Scale").is_none(), "what did not change is left alone");
    }
}
