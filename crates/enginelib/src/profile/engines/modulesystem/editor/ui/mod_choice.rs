// The mod being made: chosen the first time the editor is opened, and in the menu bar.

use super::*;

/// The mods to choose from and a name for a new one. The one chosen.
pub(super) fn choose_mod(ui: &Ui, st: &mut State) -> Option<String> {
    let mut chosen = None;
    let mut names = mod_writer::made_here();
    if !names.contains(&st.mod_name) && !st.ask_mod {
        names.insert(0, st.mod_name.clone());
    }
    for name in names {
        if ui.selectable_config(format!("{name}##mod")).selected(name == st.mod_name && !st.ask_mod).build() {
            chosen = Some(name);
        }
    }
    ui.separator();
    ui.set_next_item_width(200.0);
    let entered = ui.input_text("##new_mod", &mut st.new_mod).hint("name of a new mod").enter_returns_true(true).build();
    ui.same_line();
    let _off = ui.begin_disabled_with_cond(st.new_mod.trim().is_empty());
    if (ui.button("Create") || entered) && !st.new_mod.trim().is_empty() {
        chosen = Some(mod_writer::sanitize(&std::mem::take(&mut st.new_mod)));
    }
    chosen
}

/// Edits the mod `name`: now, or from the next start on where something was changed already (it is the present mod's, and stays
/// in the running game).
pub(super) fn set_mod(st: &mut State, name: String) {
    if let Err(e) = mod_writer::choose(&name) {
        st.status = format!("The choice is not kept: {e}");
    }
    st.ask_mod = false;
    st.next_mod = (st.edited && name != st.mod_name).then(|| name.clone());
    if !st.edited {
        st.mod_name = name;
    }
}

/// Asks which mod is to be made, the first time the editor is opened.
pub(super) fn ask_mod(ui: &Ui, st: &mut State) {
    if !st.ask_mod {
        return;
    }
    pub(super) const TITLE: &str = "Which mod are you making?";
    if !ui.is_popup_open(TITLE) {
        ui.open_popup(TITLE);
    }
    if let Some(_popup) = ui.begin_modal_popup(TITLE) {
        ui.text("Everything you save goes into it. You can change it in the menu bar.");
        ui.separator();
        if let Some(name) = choose_mod(ui, st) {
            set_mod(st, name);
            ui.close_current_popup();
        }
    }
}

/// The mod being made, first in the menu bar.
pub(super) fn mod_menu(ui: &Ui, st: &mut State) {
    ui.menu(format!("{}###mod", st.mod_name), || {
        if let Some(name) = choose_mod(ui, st) {
            set_mod(st, name);
            ui.close_current_popup();
        }
        if let Some(next) = &st.next_mod {
            ui.text_disabled(format!("{next} is opened at the next start: what you changed since this one is in {}.", st.mod_name));
        }
    });
}
