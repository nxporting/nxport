// What the editor has changed: every map entry it has touched, the selected one, and the changes in order, for undo and
// redo. The windows show it and change entries through it; it has the game apply each change and stages them for a mod's
// copies of the map files.

use std::collections::BTreeMap;

use super::backend::{self, MapEntry, Transform};
use super::bcett;
use super::formats::byml::Byml;
use super::output::{ModBuilder, Project};

/// A map entry the editor has shown: where it was then, where the mod has it, and where it is now.
pub struct Item {
    /// The object the backend knows it by.
    pub id: u64,
    pub label: String,
    pub entry: Option<MapEntry>,
    pub original: Transform,
    pub saved: Transform,
    pub now: Transform,
}

/// One change of an entry (by hash).
struct Change {
    hash: u64,
    before: Transform,
    after: Transform,
}

#[derive(Default)]
pub struct Document {
    /// By entry hash.
    items: BTreeMap<u64, Item>,
    selected: Option<u64>,
    /// The changes made, oldest first; those from `done` on are undone.
    changes: Vec<Change>,
    done: usize,
    /// The last change is a drag that goes on: more of it extends that change.
    dragging: bool,
}

impl Document {
    /// Selects the placed actor `id`; nothing if it is something else.
    pub fn select(&mut self, id: u64, label: &str) {
        let Some(actor) = backend::with(|b| b.placed_actor(id)).flatten() else {
            return;
        };
        self.finish_drag();
        let t = actor.transform;
        let item = self.items.entry(actor.hash).or_insert_with(|| Item {
            id,
            label: label.to_string(),
            entry: backend::with(|b| b.map_entry(actor.hash)).flatten(),
            original: t,
            saved: t,
            now: t,
        });
        // The entry's map file may have been loaded again since, elsewhere.
        item.id = id;
        self.selected = Some(actor.hash);
    }

    /// The selected entry: its hash and item.
    pub fn selected(&self) -> Option<(u64, &Item)> {
        let hash = self.selected?;
        Some((hash, self.items.get(&hash)?))
    }

    /// Places the entry `hash` somewhere else. With `drag`, calls until finish_drag are one change.
    pub fn set(&mut self, hash: u64, to: Transform, drag: bool) {
        let Some(item) = self.items.get(&hash) else { return };
        let before = item.now;
        if !(drag && self.dragging && self.changes.last().is_some_and(|c| c.hash == hash)) {
            self.finish_drag();
            if before == to {
                return;
            }
            self.changes.truncate(self.done);
            self.changes.push(Change { hash, before, after: to });
            self.done += 1;
        }
        self.dragging = drag;
        if let Some(last) = self.changes.last_mut() {
            last.after = to;
        }
        self.place(hash, to);
    }

    /// Ends a drag: what changes next is a change of its own.
    pub fn finish_drag(&mut self) {
        if std::mem::take(&mut self.dragging) && self.changes.last().is_some_and(|c| c.before == c.after) {
            self.changes.pop();
            self.done -= 1;
        }
    }

    pub fn can_undo(&self) -> bool {
        self.done > 0
    }

    pub fn can_redo(&self) -> bool {
        self.done < self.changes.len()
    }

    /// Takes the last change back.
    pub fn undo(&mut self) {
        self.finish_drag();
        if !self.can_undo() {
            return;
        }
        self.done -= 1;
        let Change { hash, before, .. } = self.changes[self.done];
        self.place(hash, before);
        self.selected = Some(hash);
    }

    /// Makes the last change taken back again.
    pub fn redo(&mut self) {
        self.finish_drag();
        if !self.can_redo() {
            return;
        }
        let Change { hash, after, .. } = self.changes[self.done];
        self.done += 1;
        self.place(hash, after);
        self.selected = Some(hash);
    }

    fn place(&mut self, hash: u64, to: Transform) {
        let Some(item) = self.items.get_mut(&hash) else { return };
        item.now = to;
        let id = item.id;
        backend::with(|b| b.set_transform(id, hash, to));
    }

    /// How many entries the mod does not have as they are now.
    pub fn unsaved(&self) -> usize {
        self.items.values().filter(|i| i.now != i.saved).count()
    }

    /// Adds the placements changed since the last save to `staged`, in its copies of their map files.
    pub fn stage(&self, staged: &mut ModBuilder, project: &Project) -> Result<(), String> {
        let mut files: BTreeMap<&str, Vec<(u64, &Item)>> = BTreeMap::new();
        for (&hash, item) in self.items.iter().filter(|(_, i)| i.now != i.saved) {
            let entry = item.entry.as_ref().ok_or_else(|| format!("the map file of {} was not found", item.label))?;
            if !entry.in_world {
                return Err(format!("{} is in a map file that is itself placed somewhere", item.label));
            }
            files.entry(&entry.file).or_default().push((hash, item));
        }
        for (file, items) in files {
            let path = format!("{file}.zs");
            let mut doc = bcett::open(staged, project, &path)?;
            for (hash, item) in items {
                apply(&mut doc, hash, item).ok_or_else(|| format!("{} is not in {path}", item.label))?;
            }
            bcett::stage(staged, project, &path, &doc)?;
        }
        Ok(())
    }

    /// The mod has every entry as it is now.
    pub fn saved(&mut self) {
        for item in self.items.values_mut() {
            item.saved = item.now;
        }
    }
}

/// Sets what `edit` changed in the map file's entry `hash`.
fn apply(doc: &mut Byml, hash: u64, edit: &Item) -> Option<()> {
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

    fn at(x: f32) -> Transform {
        Transform { position: [x, 0.0, 0.0], rotation: [0.0; 3], scale: [1.0; 3] }
    }

    fn item(x: f32) -> Item {
        Item { id: 0, label: String::new(), entry: None, original: at(x), saved: at(x), now: at(x) }
    }

    fn document() -> Document {
        Document { items: BTreeMap::from([(7, item(1.0)), (8, item(2.0))]), ..Default::default() }
    }

    fn x(d: &Document, hash: u64) -> f32 {
        d.items[&hash].now.position[0]
    }

    /// A reset after a save is a change to save: the entry goes back.
    #[test]
    fn a_reset_is_saved_too() {
        let mut entry = BTreeMap::new();
        entry.insert("Hash".to_string(), Byml::U64(7));
        let mut root = BTreeMap::new();
        root.insert("Actors".to_string(), Byml::Array(vec![Byml::Dict(entry)]));
        let mut doc = Byml::Dict(root);
        let read = |doc: &Byml| doc.get("Actors").unwrap().as_array().unwrap()[0].get("Translate").unwrap().as_array().unwrap()[0].as_f32();
        let mut edit = Item { now: at(5.0), ..item(1.0) };
        apply(&mut doc, 7, &edit).unwrap();
        assert_eq!(read(&doc), Some(5.0));
        (edit.saved, edit.now) = (edit.now, edit.original);
        apply(&mut doc, 7, &edit).unwrap();
        assert_eq!(read(&doc), Some(1.0));
        assert!(doc.get("Actors").unwrap().as_array().unwrap()[0].get("Scale").is_none(), "what did not change is left alone");
    }

    #[test]
    fn a_drag_is_one_change() {
        let mut d = document();
        for v in [1.1, 1.2, 1.3] {
            d.set(7, at(v), true);
        }
        d.finish_drag();
        d.set(7, at(4.0), true);
        d.undo();
        assert_eq!(x(&d, 7), 1.3);
        d.undo();
        assert_eq!(x(&d, 7), 1.0);
        assert!(!d.can_undo());
        d.redo();
        assert_eq!(x(&d, 7), 1.3);
    }

    #[test]
    fn changes_of_several_entries_undo_in_order() {
        let mut d = document();
        d.set(7, at(5.0), true);
        d.set(8, at(6.0), true);
        d.undo();
        assert_eq!((x(&d, 7), x(&d, 8)), (5.0, 2.0));
        d.undo();
        assert_eq!((x(&d, 7), x(&d, 8)), (1.0, 2.0));
        assert_eq!(d.unsaved(), 0);
    }

    #[test]
    fn a_new_change_drops_what_was_undone() {
        let mut d = document();
        d.set(7, at(5.0), false);
        d.undo();
        d.set(8, at(9.0), false);
        assert!(!d.can_redo());
        d.undo();
        assert_eq!((x(&d, 7), x(&d, 8)), (1.0, 2.0));
    }

    #[test]
    fn a_drag_back_to_its_start_is_no_change() {
        let mut d = document();
        d.set(7, at(5.0), true);
        d.set(7, at(1.0), true);
        d.finish_drag();
        assert!(!d.can_undo());
        d.set(7, at(1.0), false);
        assert!(!d.can_undo());
    }

    /// Saving on real map files (NXPORT_TOTK_ROMFS = a TotK RomFS directory), into a scratch mod: what was changed in a
    /// map file stays when an actor's change is saved into the same file, now and from the mod later.
    #[test]
    fn saves_add_up_when_present() {
        let Ok(romfs) = std::env::var("NXPORT_TOTK_ROMFS") else { return };
        let dir = std::env::temp_dir().join(format!("nxport-editor-save-{}", std::process::id()));
        let project = Project { romfs: romfs.into(), dir: Some(dir.clone()) };
        const FILE: &str = "Banc/MainField/A-1_Static.bcett.byml";
        let path = format!("{FILE}.zs");
        let place = |doc: &Byml, n: usize| doc.get("Actors").unwrap().as_array().unwrap()[n].get("Translate").unwrap().as_array().unwrap()[0].as_f32();
        let hash = |doc: &Byml, n: usize| doc.get("Actors").unwrap().as_array().unwrap()[n].get("Hash").and_then(crate::editor::ui::byml_u64).unwrap();

        // The first actor is changed in the file, the second and third live, in a save each.
        let mut doc = bcett::open(&ModBuilder::default(), &project, &path).unwrap();
        let original = doc.clone();
        let hashes = [1, 2].map(|n| hash(&doc, n));
        if let Byml::Dict(root) = &mut doc {
            if let Some(Byml::Array(actors)) = root.get_mut("Actors") {
                if let Byml::Dict(a) = &mut actors[0] {
                    a.insert("Translate".into(), Byml::Array([11.0, 0.0, 0.0].map(Byml::F32).to_vec()));
                }
            }
        }
        let live = |x| Item { entry: Some(MapEntry { file: FILE.into(), in_world: true }), now: at(x), ..item(1.0) };
        let mut staged = ModBuilder::default();
        bcett::stage(&mut staged, &project, &path, &doc).unwrap();
        Document { items: BTreeMap::from([(hashes[0], live(22.0))]), ..Default::default() }.stage(&mut staged, &project).unwrap();
        project.write(&staged).unwrap();
        let mut staged = ModBuilder::default();
        Document { items: BTreeMap::from([(hashes[1], live(33.0))]), ..Default::default() }.stage(&mut staged, &project).unwrap();
        project.write(&staged).unwrap();

        let back = bcett::open(&ModBuilder::default(), &project, &path).unwrap();
        assert_eq!([0, 1, 2].map(|n| place(&back, n)), [Some(11.0), Some(22.0), Some(33.0)]);
        // Nothing else changed.
        let (a, b) = (original.get("Actors").unwrap().as_array().unwrap(), back.get("Actors").unwrap().as_array().unwrap());
        assert_eq!(a.len(), b.len());
        assert!(a[3..] == b[3..], "the other actors are as they were");
        std::fs::remove_dir_all(&dir).ok();
    }
}
