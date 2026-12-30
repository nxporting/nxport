// The workspace drawn into the overlay's Dear ImGui context on the Presentation Thread: a menu bar (the tools' menus, then
// View with every window, and the tabs), and for the tab shown a dockspace over the window with the game's picture in its centre and the tools' windows
// on the sides they ask for; and the queued input applied to that context.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use dear_imgui_rs as imgui;
use imgui::{DockLayout, DockLayoutApply, DockNodeFlags, DockSplit, Io, Key, MouseButton, Ui, WindowKey};

use super::{Game, InputEvent, Side, Tab, Tools, Window};

/// The workspace as of the last frame: the game's window, the tab shown, and for each tab whether the game's window was docked
/// (None before its first frame) and which of the tools' windows are open; and what of that is remembered.
struct State {
    game: Game,
    tab: usize,
    docked: Vec<Option<bool>>,
    open: Vec<Vec<bool>>,
    remembered: (usize, Vec<Vec<bool>>),
}

fn state() -> &'static Mutex<Option<State>> {
    static S: Mutex<Option<State>> = Mutex::new(None);
    &S
}

/// A tab's windows' keys (stable ids; a window has a place in each tab), made once: the game's, then the tools' in order.
fn keys(tab: usize) -> &'static [WindowKey] {
    static K: OnceLock<Vec<Vec<WindowKey>>> = OnceLock::new();
    &K.get_or_init(|| {
        let Some(tools) = super::tools() else { return Vec::new() };
        let of = |t: &Tab| {
            let key = |id: &str, title: &str| WindowKey::new(format!("{id}@{}", t.id), title).unwrap();
            std::iter::once(key("ed_game", "Game")).chain(tools.windows.iter().map(|w| key(w.id, w.title))).collect()
        };
        tools.tabs.iter().map(of).collect()
    })[tab]
}

/// Where the tab shown and the open windows are remembered, for every game.
fn windows_file() -> Option<PathBuf> {
    Some(crate::config::support_dir()?.join("editor_tabs.txt"))
}

/// Where a tab has a window, and whether it is open there at first.
fn place(tab: &Tab, w: &Window) -> (Side, bool) {
    tab.windows.iter().find(|p| p.0 == w.id).map_or((w.side, false), |p| (p.1, p.2))
}

/// The tab to show a window in, `shown` being the one shown and `open` whether the window is open there.
fn tab_for(tabs: &[Tab], shown: usize, id: &str, open: bool) -> usize {
    let has = |t: &Tab| t.windows.iter().any(|p| p.0 == id);
    if open || has(&tabs[shown]) { shown } else { tabs.iter().position(has).unwrap_or(shown) }
}

/// What the file remembers: "tab=<id>", and for a window of a tab "<tab id>/<window id>=1" or "=0".
fn remembered(text: &str, tools: &Tools) -> (usize, Vec<Vec<bool>>) {
    let value = |key: &str| text.lines().find_map(|l| l.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v));
    let tab = value("tab").and_then(|id| tools.tabs.iter().position(|t| t.id == id)).unwrap_or(0);
    let open = |t: &Tab| tools.windows.iter().map(|w| value(&format!("{}/{}", t.id, w.id)).map_or(place(t, w).1, |v| v == "1")).collect();
    (tab, tools.tabs.iter().map(open).collect())
}

fn to_remember((tab, open): &(usize, Vec<Vec<bool>>), tools: &Tools) -> String {
    let mut out = format!("tab={}\n", tools.tabs[*tab].id);
    for (t, open) in tools.tabs.iter().zip(open) {
        for (w, o) in tools.windows.iter().zip(open) {
            out += &format!("{}/{}={}\n", t.id, w.id, *o as u8);
        }
    }
    out
}

/// Draws the workspace. Called from the overlay while it has focus.
pub fn render(ui: &Ui) {
    let Some(tools) = super::tools() else { return };
    let mut guard = state().lock().unwrap();
    let st = guard.get_or_insert_with(|| {
        let text = windows_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let (tab, open) = remembered(&text, tools);
        State { game: Game::default(), tab, docked: vec![None; tools.tabs.len()], remembered: (tab, open.clone()), open }
    });

    let has_tab = |t: &Tab| t.windows.iter().take(1).all(|w| (tools.has)(w.0));
    if !has_tab(&tools.tabs[st.tab]) {
        st.tab = tools.tabs.iter().position(has_tab).unwrap_or(st.tab);
    }
    (tools.frame)(ui, &st.game);
    let mut forward = Vec::new();
    for (id, front) in super::TO_SHOW.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default() {
        if let Some(i) = tools.windows.iter().position(|w| w.id == id) {
            if front {
                st.tab = tab_for(tools.tabs, st.tab, id, st.open[st.tab][i]);
                forward.push(i);
            }
            st.open[st.tab][i] = true;
        }
    }

    ui.main_menu_bar(|| {
        (tools.menus)(ui);
        ui.menu("View", || {
            for (w, open) in tools.windows.iter().zip(st.open[st.tab].iter_mut()).filter(|(w, _)| (tools.has)(w.id)) {
                ui.menu_item_toggle_no_shortcut(w.title, open, true);
            }
            if ui.menu_item("Style editor") {
                STYLE_EDITOR.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
            }
            ui.separator();
            (tools.view)(ui);
        });
        ui.text_disabled("|");
        for (i, t) in tools.tabs.iter().enumerate().filter(|(_, t)| has_tab(t)) {
            let width = ui.calc_text_size(t.title)[0];
            if ui.selectable_config(format!("{}##tab", t.title)).selected(i == st.tab).size([width, 0.0]).build() {
                st.tab = i;
            }
        }
        ui.text_disabled("|");
        (tools.status)(ui);
    });

    let (tab, keys) = (&tools.tabs[st.tab], keys(st.tab));
    // The default layout is applied only when none exists (the user's own docking sticks), or when the game's window is not
    // docked: a layout from before it had one.
    let side = |s: Side| DockLayout::tabs(tools.windows.iter().zip(&keys[1..]).filter(|(w, _)| place(tab, w).0 == s).map(|(_, k)| k));
    let layout = DockLayout::split(
        DockSplit::Down,
        tab.bottom,
        side(Side::Bottom),
        DockLayout::split(
            DockSplit::Left,
            tab.left,
            side(Side::Left),
            DockLayout::split(DockSplit::Right, tab.right / (1.0 - tab.left), side(Side::Right), DockLayout::tabs([&keys[0]])),
        ),
    );
    let was_open = (st.tab == st.remembered.0).then(|| st.remembered.1[st.tab].clone());
    for (i, (w, key)) in tools.windows.iter().zip(&keys[1..]).enumerate() {
        if st.open[st.tab][i] && was_open.as_ref().is_some_and(|o| !o[i]) {
            let at = place(tab, w).0;
            let others: Vec<&WindowKey> =
                tools.windows.iter().zip(&keys[1..]).filter(|(o, _)| place(tab, o).0 == at && o.id != w.id).map(|(_, k)| k).collect();
            let (dir, part) = match at {
                Side::Left => (imgui::sys::ImGuiDir_Left, tab.left),
                Side::Right => (imgui::sys::ImGuiDir_Right, tab.right),
                Side::Bottom => (imgui::sys::ImGuiDir_Down, tab.bottom),
            };
            // SAFETY: the current context, on its thread, before the frame's dockspace.
            unsafe { super::docking::dock_again(key, &others, &keys[0], dir, part) };
        }
    }
    // The dockspace paints the windows' background over all of it, leaving a hole only for an empty central node: with the
    // game's window there it would cover the picture. The windows draw their own backgrounds.
    let clear = ui.push_style_color(imgui::StyleColor::WindowBg, [0.0, 0.0, 0.0, 0.0]);
    let apply = if st.docked[st.tab] == Some(false) { DockLayoutApply::Replace } else { DockLayoutApply::IfMissing };
    let root = |t: &Tab| ui.get_id(format!("workspace_{}", t.id).as_str());
    let _ = ui.dockspace().root_id(root(tab)).flags(DockNodeFlags::PASSTHRU_CENTRAL_NODE).layout(&layout, apply).build();
    // The other tabs' docks stay as they are; one never shown has none yet.
    for t in tools.tabs.iter().filter(|t| t.id != tab.id) {
        // SAFETY: the current context, on its thread.
        if !unsafe { imgui::sys::igDockBuilderGetNode(root(t).into()) }.is_null() {
            let _ = ui.dockspace().root_id(root(t)).flags(DockNodeFlags::KEEP_ALIVE_ONLY).build();
        }
    }
    drop(clear);
    game_window(ui, st, &keys[0], tools);
    style_editor(ui);

    let game = st.game;
    for (i, ((w, key), open)) in tools.windows.iter().zip(&keys[1..]).zip(&mut st.open[st.tab]).enumerate() {
        if *open && (tools.has)(w.id) {
            ui.window(key).opened(open).focused(forward.contains(&i)).build(|| (w.draw)(ui, &game));
        }
    }
    if st.open != st.remembered.1 || st.tab != st.remembered.0 {
        st.remembered = (st.tab, st.open.clone());
        // A run without a window leaves the user's alone, as it does the layout.
        if let Some(file) = windows_file().filter(|_| !crate::settings::get().display.headless) {
            let _ = std::fs::write(file, to_remember(&st.remembered, tools));
        }
    }
}

/// Whether the style editor is open (View > Style editor).
static STYLE_EDITOR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Dear ImGui's style editor over the workspace's style; Keep writes it for the next start.
fn style_editor(ui: &Ui) {
    use std::sync::atomic::Ordering::Relaxed;
    if !STYLE_EDITOR.load(Relaxed) {
        return;
    }
    let mut open = true;
    ui.window("Style editor").opened(&mut open).build(|| {
        if ui.button("Keep this style") {
            // SAFETY: the current context's style, on its thread.
            if let Err(e) = crate::host::ui::theme::save(unsafe { &*imgui::sys::igGetStyle() }) {
                eprintln!("[!] Style editor: not saved: {e}");
            }
        }
        ui.same_line();
        if ui.button("Use the default at the next start") {
            crate::host::ui::theme::forget();
        }
        ui.separator();
        ui.show_default_style_editor();
    });
    if !open {
        STYLE_EDITOR.store(false, Relaxed);
    }
}

/// The game's window: where its picture is, as Blender's 3D view is an area of its own. The game renders at its shape and is
/// presented into it (gpu present); what the mouse does over it goes to the tools. Their row of tools is over it.
fn game_window(ui: &Ui, st: &mut State, key: &WindowKey, tools: &Tools) {
    use imgui::{WindowClass, WindowClassDockNodeFlags, WindowFlags};
    let class = WindowClass::new(ui.get_id("ed_game_class"))
        .dock_node_flags_override_set(WindowClassDockNodeFlags::NO_TAB_BAR | WindowClassDockNodeFlags::NO_UNDOCKING);
    ui.set_next_window_class(&class);
    let flags = WindowFlags::NO_BACKGROUND | WindowFlags::NO_SCROLLBAR | WindowFlags::NO_SCROLL_WITH_MOUSE;
    // The picture runs to the window's edges.
    let padding = ui.push_style_var(imgui::StyleVar::WindowPadding([0.0, 0.0]));
    ui.window(key).flags(flags).build(|| {
        let ([x, top], [w, all]) = (ui.cursor_screen_pos(), ui.content_region_avail());
        const PAD: f32 = 4.0;
        let row = (ui.frame_height() + 2.0 * PAD).min(all);
        ui.get_window_draw_list().add_rect([x, top], [x + w, top + row], ui.style_color(imgui::StyleColor::WindowBg)).filled(true).build();
        ui.set_cursor_screen_pos([x + PAD, top + PAD]);
        (tools.toolbar)(ui);
        let (y, h) = (top + row, all - row);
        ui.set_cursor_screen_pos([x, y]);
        let hovered = ui.is_window_hovered() && ui.io().mouse_pos()[1] >= y;
        st.game = Game { area: [x, y, w, h], hovered, drag_over: false, dropped: false };
        // The picture takes a tool's drag (a dummy item: it can be hovered and dropped on, and never holds the mouse).
        ui.dummy([w, h]);
        if let Some(target) = ui.drag_drop_target() {
            let flags = imgui::DragDropTargetFlags::BEFORE_DELIVERY | imgui::DragDropTargetFlags::NO_DRAW_DEFAULT_RECT;
            if let Some(p) = target.accept_payload_empty(super::DRAG_PAYLOAD, flags) {
                (st.game.drag_over, st.game.dropped) = (true, p.delivery);
            }
        }
        st.docked[st.tab] = Some(ui.is_window_docked());
    });
    drop(padding);
    let [dw, dh] = ui.io().display_size();
    // With viewports the area is on the desktop: relative to the game window, as the picture's area is.
    let [ox, oy] = ui.main_viewport().pos();
    let [x, y, w, h] = st.game.area;
    let (x, y) = (x - ox, y - oy);
    let docked = st.docked[st.tab] == Some(true) && dw > 0.0 && dh > 0.0;
    super::set_picture_area(docked.then_some([x / dw, y / dh, w / dw, h / dh]));
    #[cfg(target_os = "macos")]
    crate::host::display::screen_shape();
}

/// Where the mouse is for Dear ImGui: the last position event, moved by the steering while a canvas takes it.
fn virtual_pos() -> &'static Mutex<[f32; 2]> {
    static P: Mutex<[f32; 2]> = Mutex::new([0.0; 2]);
    &P
}

/// Where the game window's area starts in Dear ImGui's coordinates: its place on the desktop with viewports, else zero.
fn origin() -> [f32; 2] {
    #[cfg(any(target_os = "macos", windows))]
    return super::viewports::main_origin();
    #[cfg(not(any(target_os = "macos", windows)))]
    [0.0; 2]
}

/// The queued input, applied to the overlay's Dear ImGui io (Presentation Thread, before the frame).
pub fn apply_input(io: &mut Io) {
    super::CANVAS_STEERS.store(super::CANVAS_ASK.swap(false, std::sync::atomic::Ordering::Relaxed), std::sync::atomic::Ordering::Relaxed);
    for ev in super::drain_input() {
        match ev {
            InputEvent::MousePos(x, y) => {
                let [w, h] = io.display_size();
                let [ox, oy] = origin();
                io.add_mouse_pos_event([ox + x * w, oy + y * h]);
                *virtual_pos().lock().unwrap() = [ox + x * w, oy + y * h];
            }
            InputEvent::MouseScreen(x, y) => {
                io.add_mouse_pos_event([x, y]);
                *virtual_pos().lock().unwrap() = [x, y];
            }
            InputEvent::MouseButton(b, down) => {
                let btn = match b {
                    0 => MouseButton::Left,
                    1 => MouseButton::Right,
                    _ => MouseButton::Middle,
                };
                io.add_mouse_button_event(btn, down);
            }
            InputEvent::MouseSteer(x, y) => {
                let [w, h] = io.display_size();
                if super::canvas_steers() {
                    let mut at = virtual_pos().lock().unwrap();
                    let [ox, oy] = origin();
                    *at = [(at[0] + x * w).clamp(ox, ox + w), (at[1] + y * h).clamp(oy, oy + h)];
                    io.add_mouse_pos_event(*at);
                    continue;
                }
                if let Ok(mut steered) = super::STEERED.lock() {
                    *steered = [steered[0] + x * w, steered[1] + y * h];
                }
            }
            InputEvent::MouseWheel(x, y) => io.add_mouse_wheel_event([x, y]),
            InputEvent::Key(code, down) => {
                if let Some(key) = key_for(code) {
                    io.add_key_event(key, down);
                }
            }
            InputEvent::Char(c) => {
                if let Some(c) = char::from_u32(c) {
                    io.add_input_character(c);
                }
            }
            InputEvent::Mods { shift, ctrl, alt, sup } => {
                io.add_key_event(Key::ModShift, shift);
                io.add_key_event(Key::ModCtrl, ctrl);
                io.add_key_event(Key::ModAlt, alt);
                io.add_key_event(Key::ModSuper, sup);
            }
        }
    }
}

/// macOS virtual key codes for the keys Dear ImGui's widgets and the editor use (as host/ui/window.rs maps them).
fn key_for(code: u16) -> Option<Key> {
    Some(match code {
        48 => Key::Tab,
        29 => Key::Key0,
        18 => Key::Key1,
        19 => Key::Key2,
        20 => Key::Key3,
        21 => Key::Key4,
        23 => Key::Key5,
        22 => Key::Key6,
        26 => Key::Key7,
        28 => Key::Key8,
        25 => Key::Key9,
        82 => Key::Keypad0,
        83 => Key::Keypad1,
        84 => Key::Keypad2,
        85 => Key::Keypad3,
        86 => Key::Keypad4,
        87 => Key::Keypad5,
        88 => Key::Keypad6,
        89 => Key::Keypad7,
        91 => Key::Keypad8,
        92 => Key::Keypad9,
        65 => Key::KeypadDecimal,
        78 => Key::KeypadSubtract,
        47 => Key::Period,
        27 => Key::Minus,
        24 => Key::Equal,
        123 => Key::LeftArrow,
        124 => Key::RightArrow,
        125 => Key::DownArrow,
        126 => Key::UpArrow,
        116 => Key::PageUp,
        121 => Key::PageDown,
        115 => Key::Home,
        119 => Key::End,
        117 => Key::Delete,
        51 => Key::Backspace,
        49 => Key::Space,
        36 => Key::Enter,
        76 => Key::KeypadEnter,
        53 => Key::Escape,
        0 => Key::A,
        2 => Key::D,
        12 => Key::Q,
        13 => Key::W,
        14 => Key::E,
        8 => Key::C,
        9 => Key::V,
        1 => Key::S,
        5 => Key::G,
        15 => Key::R,
        7 => Key::X,
        16 => Key::Y,
        6 => Key::Z,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    static TABS: [Tab; 2] = [
        Tab { id: "map", title: "Map", windows: &[("a", Side::Left, true), ("b", Side::Bottom, false)], left: 0.2, right: 0.2, bottom: 0.2 },
        Tab { id: "logic", title: "Logic", windows: &[("c", Side::Bottom, true)], left: 0.2, right: 0.2, bottom: 0.5 },
    ];
    static TOOLS: Tools = Tools {
        windows: &[
            Window { id: "a", title: "A", side: Side::Left, draw: |_, _| {} },
            Window { id: "b", title: "B", side: Side::Right, draw: |_, _| {} },
            Window { id: "c", title: "C", side: Side::Right, draw: |_, _| {} },
        ],
        tabs: &TABS,
        menus: |_| {},
        view: |_| {},
        status: |_| {},
        toolbar: |_| {},
        frame: |_, _| {},
        focus: |_| {},
        has: |_| true,
    };

    #[test]
    fn a_window_is_shown_where_a_tab_has_it() {
        assert_eq!(tab_for(&TABS, 0, "b", false), 0);
        assert_eq!(tab_for(&TABS, 0, "c", false), 1);
        assert_eq!(tab_for(&TABS, 0, "c", true), 0);
        assert_eq!(tab_for(&TABS, 1, "none", false), 1);
    }

    #[test]
    fn open_windows_are_remembered_by_tab() {
        let first = remembered("", &TOOLS);
        assert_eq!(first, (0, vec![vec![true, false, false], vec![false, false, true]]));
        let changed = (1, vec![vec![false, true, false], vec![true, false, true]]);
        assert_eq!(remembered(&to_remember(&changed, &TOOLS), &TOOLS), changed);
    }
}
