// The Actor window: moves, turns and scales the selected actor.

use dear_imgui_rs::Ui;

use super::backend;
use super::document::Document;
use super::output::ModBuilder;

#[derive(Default)]
pub struct ActorPanel {
    status: String,
}

impl ActorPanel {
    pub fn draw(&mut self, ui: &Ui, doc: &mut Document, staged: &mut ModBuilder, mod_name: &str) {
        let Some((hash, item)) = doc.selected() else {
            ui.text_disabled("Select an actor in the Inspector.");
            return;
        };
        let id = item.id;
        let actor = backend::with(|b| b.placed_actor(id)).flatten().filter(|a| a.hash == hash);
        ui.text(&item.label);
        ui.text_disabled(format!("Map file  {}", item.entry.as_ref().map_or("not found", |e| e.file.as_str())));
        ui.text_disabled(format!("Hash  {hash:#018x}"));
        match &actor {
            None => ui.text_disabled("Its map file is not loaded now."),
            Some(a) if !a.spawned => ui.text_disabled("Not spawned now: changes show when it spawns."),
            _ => {}
        }
        ui.separator();
        let (mut t, original) = (item.now, item.original);
        {
            let _off = ui.begin_disabled_with_cond(actor.is_none());
            let _width = ui.push_item_width(-90.0);
            let mut degrees = t.rotation.map(f32::to_degrees);
            let mut changed = ui.drag_config("Translate").speed(0.05).build_array(ui, &mut t.position);
            if ui.drag_config("Rotate").speed(0.5).build_array(ui, &mut degrees) {
                t.rotation = degrees.map(f32::to_radians);
                changed = true;
            }
            changed |= ui.drag_config("Scale").speed(0.01).range(0.01, 100.0).build_array(ui, &mut t.scale);
            t.scale = t.scale.map(|s| s.max(0.01));
            if changed {
                doc.set(hash, t, true);
            }
            if ui.button("Reset to original") {
                doc.set(hash, original, false);
            }
        }
        ui.same_line();
        if ui.button(format!("Save to mod ({})", doc.unsaved())) {
            self.status = match doc.save(staged, mod_name) {
                Ok(s) => s,
                Err(e) => format!("Not saved: {e}"),
            };
        }
        if !self.status.is_empty() {
            ui.text_wrapped(&self.status);
        }
    }
}
