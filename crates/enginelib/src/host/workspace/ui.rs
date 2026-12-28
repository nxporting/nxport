// The workspace drawn into the overlay's Dear ImGui context on the Presentation Thread: a menu bar (the tools' menus, then
// View with every window), and a dockspace over the window with the game's picture in its centre and the tools' windows
// on the sides they ask for; and the queued input applied to that context.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use dear_imgui_rs as imgui;
use imgui::{DockLayout, DockLayoutApply, DockNodeFlags, DockSplit, Io, Key, MouseButton, Ui, WindowKey};

use super::{Game, InputEvent, Side};

/// The workspace as of the last frame: the game's window, whether it was docked (None before its first frame), which of
/// the tools' windows are open, and those as last remembered.
struct State {
    game: Game,
    game_docked: Option<bool>,
    open: Vec<bool>,
    remembered: Vec<bool>,
}

fn state() -> &'static Mutex<Option<State>> {
    static S: Mutex<Option<State>> = Mutex::new(None);
    &S
}

/// The windows' keys (stable ids), made once: the game's, then the tools' in order.
fn keys() -> &'static [WindowKey] {
    static K: OnceLock<Vec<WindowKey>> = OnceLock::new();
    K.get_or_init(|| {
        let tools = super::tools().map_or(&[][..], |t| t.windows);
        std::iter::once(WindowKey::new("ed_game", "Game").unwrap())
            .chain(tools.iter().map(|w| WindowKey::new(w.id, w.title).unwrap()))
            .collect()
    })
}

/// Where the open windows are remembered, for every game.
fn windows_file() -> Option<PathBuf> {
    Some(crate::config::support_dir()?.join("editor_windows2.txt"))
}

/// What the default layout gives each side, as parts of the workspace.
const LEFT: f32 = 0.22;
const RIGHT: f32 = 0.22;
const BOTTOM: f32 = 0.06;

/// Draws the workspace. Called from the overlay while it has focus.
pub fn render(ui: &Ui) {
    let Some(tools) = super::tools() else { return };
    let keys = keys();
    let mut guard = state().lock().unwrap();
    let st = guard.get_or_insert_with(|| {
        // One line per window, "title=1" or "title=0" ("title" alone: open); a window not named keeps its default.
        let text = windows_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let saved = |title: &str| {
            text.lines().find_map(|l| match l.split_once('=') {
                Some((t, v)) if t == title => Some(v == "1"),
                None if l == title => Some(true),
                _ => None,
            })
        };
        let open: Vec<bool> = tools.windows.iter().map(|w| saved(w.title).unwrap_or(w.open)).collect();
        State { game: Game::default(), game_docked: None, remembered: open.clone(), open }
    });

    (tools.frame)(ui, &st.game);
    let mut forward = Vec::new();
    for (id, front) in super::TO_SHOW.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default() {
        if let Some(i) = tools.windows.iter().position(|w| w.id == id) {
            st.open[i] = true;
            forward.extend(front.then_some(i));
        }
    }

    ui.main_menu_bar(|| {
        (tools.menus)(ui);
        ui.menu("View", || {
            for (w, open) in tools.windows.iter().zip(st.open.iter_mut()) {
                if ui.menu_item(w.title) {
                    *open = !*open;
                }
            }
            if ui.menu_item("Style editor") {
                STYLE_EDITOR.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
            }
            ui.separator();
            (tools.view)(ui);
        });
        (tools.status)(ui);
    });

    // The default layout is applied only when none exists (the user's own docking sticks), or when the game's window is not
    // docked: a layout from before it had one.
    let side = |s: Side| DockLayout::tabs(tools.windows.iter().zip(&keys[1..]).filter(|(w, _)| w.side == s).map(|(_, k)| k));
    let layout = DockLayout::split(
        DockSplit::Down,
        BOTTOM,
        side(Side::Bottom),
        DockLayout::split(
            DockSplit::Left,
            LEFT,
            side(Side::Left),
            DockLayout::split(DockSplit::Right, RIGHT / (1.0 - LEFT), side(Side::Right), DockLayout::tabs([&keys[0]])),
        ),
    );
    for (i, (w, key)) in tools.windows.iter().zip(&keys[1..]).enumerate() {
        if st.open[i] && !st.remembered[i] {
            let others: Vec<&WindowKey> = tools.windows.iter().zip(&keys[1..]).filter(|(o, _)| o.side == w.side && o.id != w.id).map(|(_, k)| k).collect();
            let (dir, part) = match w.side {
                Side::Left => (imgui::sys::ImGuiDir_Left, LEFT),
                Side::Right => (imgui::sys::ImGuiDir_Right, RIGHT),
                Side::Bottom => (imgui::sys::ImGuiDir_Down, BOTTOM),
            };
            // SAFETY: the current context, on its thread, before the frame's dockspace.
            unsafe { super::docking::dock_again(key, &others, &keys[0], dir, part) };
        }
    }
    // The dockspace paints the windows' background over all of it, leaving a hole only for an empty central node: with the
    // game's window there it would cover the picture. The windows draw their own backgrounds.
    let clear = ui.push_style_color(imgui::StyleColor::WindowBg, [0.0, 0.0, 0.0, 0.0]);
    let apply = if st.game_docked == Some(false) { DockLayoutApply::Replace } else { DockLayoutApply::IfMissing };
    let _ = ui.dockspace().flags(DockNodeFlags::PASSTHRU_CENTRAL_NODE).layout(&layout, apply).build();
    drop(clear);
    game_window(ui, st, &keys[0]);
    style_editor(ui);

    let game = st.game;
    for (i, ((w, key), open)) in tools.windows.iter().zip(&keys[1..]).zip(&st.open).enumerate() {
        if *open {
            ui.window(key).focused(forward.contains(&i)).build(|| (w.draw)(ui, &game));
        }
    }
    if st.open != st.remembered {
        if let Some(file) = windows_file() {
            let lines: Vec<String> = tools.windows.iter().zip(&st.open).map(|(w, o)| format!("{}={}", w.title, *o as u8)).collect();
            let _ = std::fs::write(file, lines.join("\n"));
        }
        st.remembered = st.open.clone();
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
            if let Err(e) = crate::host::ui_theme::save(unsafe { &*imgui::sys::igGetStyle() }) {
                eprintln!("[!] Style editor: not saved: {e}");
            }
        }
        ui.same_line();
        if ui.button("Use the default at the next start") {
            crate::host::ui_theme::forget();
        }
        ui.separator();
        ui.show_default_style_editor();
    });
    if !open {
        STYLE_EDITOR.store(false, Relaxed);
    }
}

/// The game's window: where its picture is, as Blender's 3D view is an area of its own. The game renders at its shape and is
/// presented into it (gpu present); what the mouse does over it goes to the tools.
fn game_window(ui: &Ui, st: &mut State, key: &WindowKey) {
    use imgui::{WindowClass, WindowClassDockNodeFlags, WindowFlags};
    let class = WindowClass::new(ui.get_id("ed_game_class"))
        .dock_node_flags_override_set(WindowClassDockNodeFlags::NO_TAB_BAR | WindowClassDockNodeFlags::NO_UNDOCKING);
    ui.set_next_window_class(&class);
    let flags = WindowFlags::NO_BACKGROUND | WindowFlags::NO_SCROLLBAR | WindowFlags::NO_SCROLL_WITH_MOUSE;
    // The picture runs to the window's edges.
    let padding = ui.push_style_var(imgui::StyleVar::WindowPadding([0.0, 0.0]));
    ui.window(key).flags(flags).build(|| {
        let ([x, y], [w, h]) = (ui.cursor_screen_pos(), ui.content_region_avail());
        st.game = Game { area: [x, y, w, h], hovered: ui.is_window_hovered(), drag_over: false, dropped: false };
        // The picture takes a tool's drag (a dummy item: it can be hovered and dropped on, and never holds the mouse).
        ui.dummy([w, h]);
        if let Some(target) = ui.drag_drop_target() {
            let flags = imgui::DragDropTargetFlags::BEFORE_DELIVERY | imgui::DragDropTargetFlags::NO_DRAW_DEFAULT_RECT;
            if let Some(p) = target.accept_payload_empty(super::DRAG_PAYLOAD, flags) {
                (st.game.drag_over, st.game.dropped) = (true, p.delivery);
            }
        }
        st.game_docked = Some(ui.is_window_docked());
    });
    drop(padding);
    let [dw, dh] = ui.io().display_size();
    // With viewports the area is on the desktop: relative to the game window, as the picture's area is.
    let [ox, oy] = ui.main_viewport().pos();
    let [x, y, w, h] = st.game.area;
    let (x, y) = (x - ox, y - oy);
    let docked = st.game_docked == Some(true) && dw > 0.0 && dh > 0.0;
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
