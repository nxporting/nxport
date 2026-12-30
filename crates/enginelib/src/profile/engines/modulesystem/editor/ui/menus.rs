// The menus, and the lines at the end of the menu bar and under the picture.

use super::*;

/// The menus' shortcuts, by the host's key for them (either key works on both).
#[cfg(target_vendor = "apple")]
pub(super) const SHORTCUTS: (&str, &str, &str) = ("Cmd+S", "Cmd+Z", "Shift+Cmd+Z");
#[cfg(not(target_vendor = "apple"))]
pub(super) const SHORTCUTS: (&str, &str, &str) = ("Ctrl+S", "Ctrl+Z", "Ctrl+Shift+Z");

pub(super) fn menus(ui: &Ui, st: &mut State) {
    let (save, undo, redo) = SHORTCUTS;
    mod_menu(ui, st);
    let project = Project::current(&st.mod_name);
    ui.menu("File", || {
        if ui.menu_item_enabled_selected_with_shortcut("Save", save, false, st.unsaved() > 0) {
            st.save();
        }
        if super::super::new_stage::AT.get().is_some() {
            ui.separator();
            ui.input_text("##new_stage", &mut st.new_stage).hint("new stage name").build();
            if ui.menu_item_enabled_selected_no_shortcut("Save as new stage", false, !st.new_stage.is_empty()) {
                st.save_as_new_stage();
            }
            ui.separator();
        }
        if st.journal.left() > 0 {
            ui.separator();
            let count = st.journal.left();
            if ui.menu_item(format!("Restore {count} changes from the last time")) {
                st.status = match st.journal.restore(&mut st.document, &project) {
                    Ok(n) => format!("{n} changes restored."),
                    Err(e) => format!("Changes are not kept: {e}"),
                };
            }
            if ui.menu_item("Throw them away") {
                if let Err(e) = st.journal.discard() {
                    st.status = e;
                }
            }
            ui.separator();
        }
        if ui.menu_item_enabled_selected_no_shortcut("Discard unsaved files", false, st.out.len() + taken_out(&st.out).count() > 0) {
            st.out.clear();
            st.changes.read_again();
        }
    });
    ui.menu("Edit", || {
        if ui.menu_item_enabled_selected_with_shortcut("Undo", undo, false, st.document.can_undo()) {
            st.document.undo();
        }
        if ui.menu_item_enabled_selected_with_shortcut("Redo", redo, false, st.document.can_redo()) {
            st.document.redo();
        }
    });
}

/// The camera and the primitive models, in View.
pub(super) fn view(ui: &Ui, st: &mut State) {
    let mut t = crate::gpu::line_thickness();
    if ui.slider_f32("Line thickness (Ctrl+Alt +/-)", &mut t, THICKNESS_RANGE.0, THICKNESS_RANGE.1) {
        set_line_thickness(t);
    }
    if let Some(mut on) = super::super::with(|b| b.free_camera()).flatten() {
        if ui.menu_item_toggle_no_shortcut("Free camera", &mut on, true) {
            super::super::with(|b| b.set_free_camera(on));
        }
        ui.menu_item_toggle_no_shortcut("Fly the camera", &mut st.camera.fly, true);
        ui.menu_item_toggle_no_shortcut("Controller steers the camera", &mut st.camera.controller, true);
        ui.menu_item_toggle_no_shortcut("Load around the camera", &mut st.camera.load_around, true);
        if super::super::with(|b| b.frozen()).flatten().is_some() {
            ui.menu_item_toggle_no_shortcut("Freeze time", &mut st.camera.freeze, true);
        }
    }
    if let Some(mut on) = super::super::with(|b| b.primitives_shown()).flatten() {
        if ui.menu_item_toggle_no_shortcut("BancPrimitiveModel", &mut on, true) {
            super::super::with(|b| b.show_primitives(on));
        }
        ui.menu_item_toggle_no_shortcut("Rails", &mut st.show_rails, true);
    }
    if let Some(mut on) = super::super::with(|b| b.depths_lit()).flatten() {
        if ui.menu_item_toggle_no_shortcut("Light the Depths", &mut on, true) {
            super::super::with(|b| b.light_depths(on));
        }
    }
    let mut on = crate::profile::engines::modulesystem::engine::physics::physics_draw::shown();
    if ui.menu_item_toggle_no_shortcut("Draw collision", &mut on, true) {
        crate::profile::engines::modulesystem::engine::physics::physics_draw::show(on);
    }
    let mut on = crate::profile::engines::modulesystem::engine::physics::navmesh_draw::shown();
    if ui.menu_item_toggle_no_shortcut("Draw navmesh", &mut on, true) {
        crate::profile::engines::modulesystem::engine::physics::navmesh_draw::show(on);
    }
}

/// How much is unsaved, and what was done last, at the end of the menu bar.
pub(super) fn status(ui: &Ui, st: &mut State) {
    let unsaved = st.unsaved();
    {
        let _off = ui.begin_disabled_with_cond(unsaved == 0 || st.pending.is_some());
        if ui.small_button("Save") {
            st.save();
        }
    }
    // An app on iOS cannot start itself again.
    if !cfg!(target_os = "ios") {
        let _off = ui.begin_disabled_with_cond(st.pending.is_some());
        if ui.small_button("Test") {
            st.test();
        }
        if ui.is_item_hovered() {
            ui.tooltip_text("Saves the mod, starts the game again and goes back here.\nWhat was played since the game's own last save is lost.");
        }
    }
    match unsaved {
        0 => {}
        1 => ui.text_disabled("1 unsaved change"),
        n => ui.text_disabled(format!("{n} unsaved changes")),
    }
    ui.text_disabled(&st.status);
}

/// The tools along the bottom: what the handles do, and how the world is held.
pub(super) fn tools(ui: &Ui, st: &mut State) {
    for (label, mode, key) in [("Move", Mode::Move, "1"), ("Turn", Mode::Turn, "2"), ("Size", Mode::Size, "3")] {
        if ui.radio_button_bool(format!("{label} ({key})"), st.gizmo.mode == mode) {
            st.gizmo.set_mode(mode);
        }
        ui.same_line();
    }
    ui.text_disabled("|");
    ui.same_line();
    if super::super::with(|b| b.free_camera()).flatten().is_some() && super::super::with(|b| b.frozen()).flatten().is_some() {
        ui.checkbox("Freeze time", &mut st.camera.freeze);
        ui.same_line();
    }
    if super::super::with(|b| b.can_reset()) == Some(true) {
        if ui.small_button("Reset to placement") {
            super::super::with(|b| b.reset_to_placement());
        }
        if ui.is_item_hovered() {
            ui.tooltip_text("Every placed object back where its map puts it (the game's own reset)");
        }
        ui.same_line();
    }
    if let Some(mut on) = super::super::with(|b| b.primitives_shown()).flatten() {
        if ui.checkbox("Show areas", &mut on) {
            super::super::with(|b| b.show_primitives(on));
        }
    }
}
