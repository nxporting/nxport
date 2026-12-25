// The Selected window: moves, turns and scales the selected actor, copies it, removes it, and edits its fields.

use dear_imgui_rs::Ui;

use super::document::{Document, Parameters};
use super::ui::field_widget;

pub fn draw(ui: &Ui, doc: &mut Document) {
    if let Some(actor) = doc.runtime() {
        runtime(ui, actor);
        return;
    }
    let Some((hash, item)) = doc.selected() else {
        ui.text_disabled("Click something in the game, or pick it in World.");
        return;
    };
    let id = item.id;
    let actor = super::with(|b| b.placed_actor(id)).flatten().filter(|a| a.hash == hash);
    let new = !item.exists_saved;
    ui.text(&item.label);
    ui.text_disabled(format!("Map file  {}", item.entry.as_ref().map_or("not found", |e| e.file.as_str())));
    ui.text_disabled(format!("Hash  {hash:#018x}"));
    if !item.exists_now {
        ui.text_disabled("Removed: Save takes it out of its map file.");
        return;
    }
    match &actor {
        None if new => ui.text_disabled("New: Save adds it to its map file. It is not in the world now."),
        _ if new => ui.text_disabled("New: Save adds it to its map file."),
        None => ui.text_disabled("Its map file is not loaded now."),
        Some(a) if !a.spawned => ui.text_disabled("Not spawned now: changes show when it spawns."),
        _ => {}
    }
    if ui.button("Duplicate") {
        doc.duplicate(hash);
        return;
    }
    ui.same_line();
    if ui.button("Delete") {
        doc.remove(hash);
        return;
    }
    ui.separator();
    let (mut t, original) = (item.now, item.original);
    {
        let _off = ui.begin_disabled_with_cond(actor.is_none() && !new);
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
    ui.separator();
    let Some((_, item)) = doc.selected() else { return };
    let mut edited = None;
    match &item.parameters {
        Parameters::Reading(_) => ui.text_disabled("Reading its map file..."),
        Parameters::Unknown(why) => ui.text_disabled(format!("Parameters: {why}")),
        Parameters::Read { now, .. } if now.is_empty() => ui.text_disabled("No fields of its own."),
        Parameters::Read { now, .. } => {
            ui.text_disabled("Fields (take effect when the area is loaded again)");
            let _width = ui.push_item_width(-160.0);
            for (name, value) in now {
                if let Some(to) = field_widget(ui, name, value) {
                    edited = Some((name.clone(), to));
                }
            }
        }
    }
    if let Some((name, to)) = edited {
        doc.set_parameter(hash, &name, to);
    }
}

/// An actor the game spawned at run time: what it is and where, to look at (it has no map entry to edit).
fn runtime(ui: &Ui, actor: u64) {
    use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
    let a = Actor(actor);
    ui.text(a.name().unwrap_or_else(|| "Actor".to_string()));
    let placed = super::with(|b| b.runtime_placed(actor)).flatten();
    ui.text_disabled(match placed {
        Some(p) if p.set_by_game => "Spawned by the game, and placed anew by it every frame (worn, carried, ...): move what it follows.",
        Some(_) => "Spawned by the game: not in a map file. It can be moved while the game runs; that is not saved.",
        None => "Spawned by the game: not in a map file, and not made from a placement, so it can be looked at, not edited.",
    });
    match a.position() {
        Some([x, y, z]) => ui.text_disabled(format!("Position  {x:.2}, {y:.2}, {z:.2}")),
        None => ui.text_disabled("Position  unknown"),
    }
}
