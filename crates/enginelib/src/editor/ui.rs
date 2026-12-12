// The editor's Dear ImGui side: a docking workspace drawn into the overlay's context on the Presentation Thread (so
// panels dock around the game, which shows through the dockspace's passthrough central node), the queued input applied
// to that context, and the panels themselves. The portable core is in mod.rs.
//
// Layout: a menu bar (File / Edit / View), then a dockspace over the viewport with a default split: Outliner on the left,
// Properties and Actor on the right, the game in the centre. Outliner and Properties edit a map file; Inspector lists
// the live objects (through the backend), and Actor edits the one selected there (through the Document).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use dear_imgui_rs as imgui;
use imgui::{DockLayout, DockLayoutApply, DockNodeFlags, DockSplit, Io, Key, MouseButton, Ui, WindowKey};

use super::actor_panel;
use super::backend::{self, FieldValue};
use super::bcett;
use super::document::Document;
use super::gizmo::{Gizmo, Mode};
use super::journal::Journal;
use super::bake::byml::Byml;
use super::output::{ModBuilder, Project, DEFAULT_MOD};
use super::InputEvent;

/// The docking window keys (stable ids), created once.
struct Keys {
    outliner: WindowKey,
    props: WindowKey,
    inspector: WindowKey,
    actor: WindowKey,
    fileov: WindowKey,
    tools: WindowKey,
    game: WindowKey,
}

fn keys() -> &'static Keys {
    static K: OnceLock<Keys> = OnceLock::new();
    K.get_or_init(|| Keys {
        outliner: WindowKey::new("ed_map_file", "Map file").unwrap(),
        props: WindowKey::new("ed_map_entry", "Map file entry").unwrap(),
        inspector: WindowKey::new("ed_world", "World").unwrap(),
        actor: WindowKey::new("ed_selected", "Selected").unwrap(),
        fileov: WindowKey::new("ed_fileov", "File Override").unwrap(),
        tools: WindowKey::new("ed_tools", "Tools").unwrap(),
        game: WindowKey::new("ed_game", "Game").unwrap(),
    })
}

struct State {
    /// The Game window at the last frame: its area (pixels: x, y, width, height), whether the mouse is over it, and
    /// whether it was docked (None before its first frame).
    game: [f32; 4],
    game_hovered: bool,
    game_docked: Option<bool>,
    show_outliner: bool,
    show_props: bool,
    show_inspector: bool,
    show_actor: bool,
    show_fileov: bool,
    // Map (bcett) editing.
    path: String,
    doc: Option<Byml>,
    /// The map file `doc` is, and whether it was changed since it was loaded or saved.
    doc_path: String,
    doc_changed: bool,
    actors: Vec<String>, // Gyaml names, index-aligned with the Actors array
    filter: String,
    selected: Option<usize>,
    loaded_sel: Option<usize>,
    srt: [[f32; 3]; 3], // translate, rotate, scale of the selected actor
    // Output mod.
    out: ModBuilder,
    mod_name: String,
    status: String,
    // Inspector (live objects).
    insp: Arc<Vec<backend::EditorObject>>,
    /// The selected object's id.
    insp_sel: Option<u64>,
    insp_filter: String,
    /// Where the mouse was pressed in the game's picture, for a click there.
    pressed: Option<[f32; 2]>,
    /// The part of the Inspector the tree takes.
    insp_split: f32,
    document: Document,
    /// What the game is doing for the File plane (it loads and saves the map files): its answer, when it has one.
    pending: Option<std::sync::mpsc::Receiver<Done>>,
    journal: Journal,
    gizmo: Gizmo,
    camera: Camera,
    /// Scenes whose environment can be switched, with the env set chosen in each one's combo and the active one.
    env_scenes: Vec<(u64, String, Vec<(u32, String)>, usize, usize)>,
    // File Override.
    fo_target: String,
    fo_source: String,
    /// The open windows, as remembered.
    open_saved: Vec<&'static str>,
}

/// Where the open windows are remembered, for every game.
fn windows_file() -> Option<PathBuf> {
    Some(crate::config::support_dir()?.join("editor_windows2.txt"))
}

impl Default for State {
    fn default() -> Self {
        let mut state = State {
            game: [0.0; 4],
            game_hovered: false,
            game_docked: None,
            show_outliner: false,
            show_props: false,
            show_inspector: true,
            show_actor: true,
            show_fileov: false,
            path: "Banc/MainField/A-1_Static.bcett.byml.zs".to_string(),
            doc: None,
            doc_path: String::new(),
            doc_changed: false,
            actors: Vec::new(),
            filter: String::new(),
            selected: None,
            loaded_sel: None,
            srt: [[0.0; 3]; 3],
            out: ModBuilder::default(),
            mod_name: DEFAULT_MOD.to_string(),
            status: String::new(),
            insp: Arc::default(),
            insp_sel: None,
            insp_filter: String::new(),
            pressed: None,
            insp_split: 0.6,
            document: Document::default(),
            pending: None,
            journal: Journal::default(),
            gizmo: Gizmo::default(),
            camera: Camera::NEW,
            env_scenes: Vec::new(),
            fo_target: String::new(),
            fo_source: String::new(),
            open_saved: Vec::new(),
        };
        if let Some(text) = windows_file().and_then(|f| std::fs::read_to_string(f).ok()) {
            for (name, open) in state.windows() {
                *open = text.lines().any(|l| l == name);
            }
        }
        state.open_saved = state.open_windows();
        state
    }
}

impl State {
    fn windows(&mut self) -> [(&'static str, &mut bool); 5] {
        [
            ("Map file", &mut self.show_outliner),
            ("Map file entry", &mut self.show_props),
            ("World", &mut self.show_inspector),
            ("Selected", &mut self.show_actor),
            ("File Override", &mut self.show_fileov),
        ]
    }

    fn open_windows(&mut self) -> Vec<&'static str> {
        self.windows().into_iter().filter(|(_, open)| **open).map(|(name, _)| name).collect()
    }

    /// Remembers which windows are open, when that changed.
    fn remember_windows(&mut self) {
        let open = self.open_windows();
        if open != self.open_saved {
            if let Some(file) = windows_file() {
                if let Err(e) = std::fs::write(&file, open.join("\n")) {
                    self.status = format!("{}: {e}", file.display());
                }
            }
            self.open_saved = open;
        }
    }
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State::default()))
}

/// Draw the editor workspace. Called from the overlay while the editor has focus.
pub fn render(ui: &Ui, _w: f32, _h: f32) {
    let k = keys();
    let mut guard = state().lock().unwrap();
    let st = &mut *guard;

    // A drag ends when no widget is held any more. Dear ImGui reports Cmd as Ctrl on a Mac.
    if !ui.is_any_item_active() && !st.gizmo.dragging() {
        st.document.finish_drag();
    }
    st.document.update();
    st.take_done();
    let project = Project::current(&st.mod_name);
    if let Err(e) = st.journal.update(&mut st.document, &project) {
        st.status = format!("Changes are not kept: {e}");
    }
    let selected = st.document.selected().map(|(hash, item)| (item.id, hash));
    backend::with(|b| b.mark_selected(selected));
    let io = ui.io();
    if (io.key_ctrl() || io.key_super()) && !io.want_text_input() && !ui.is_any_item_active() {
        if ui.is_key_pressed(Key::Z) {
            if io.key_shift() {
                st.document.redo();
            } else {
                st.document.undo();
            }
        }
        if ui.is_key_pressed(Key::S) {
            st.save();
        }
    }

    super::session::update();
    st.camera.update(ui, st.game, st.game_hovered);
    handles(ui, st);
    click_select(ui, st, &project);

    ui.main_menu_bar(|| {
        ui.menu("File", || {
            if ui.menu_item_enabled_selected_with_shortcut("Save", "Cmd+S", false, st.unsaved() > 0) {
                st.save();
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
            if ui.menu_item_enabled_selected_no_shortcut("Discard unsaved files", false, st.out.len() > 0) {
                st.out.clear();
            }
        });
        ui.menu("Edit", || {
            if ui.menu_item_enabled_selected_with_shortcut("Undo", "Cmd+Z", false, st.document.can_undo()) {
                st.document.undo();
            }
            if ui.menu_item_enabled_selected_with_shortcut("Redo", "Shift+Cmd+Z", false, st.document.can_redo()) {
                st.document.redo();
            }
        });
        ui.menu("View", || {
            if ui.menu_item("World") {
                st.show_inspector = !st.show_inspector;
            }
            if ui.menu_item("Selected") {
                st.show_actor = !st.show_actor;
            }
            if ui.menu_item("Map file") {
                st.show_outliner = !st.show_outliner;
            }
            if ui.menu_item("Map file entry") {
                st.show_props = !st.show_props;
            }
            if ui.menu_item("File Override") {
                st.show_fileov = !st.show_fileov;
            }
            ui.separator();
            if let Some(mut on) = backend::with(|b| b.free_camera()).flatten() {
                if ui.menu_item_toggle_no_shortcut("Free camera", &mut on, true) {
                    backend::with(|b| b.set_free_camera(on));
                }
                if let Some(mut on) = backend::with(|b| b.debug_camera()).flatten() {
                    if ui.menu_item_toggle_no_shortcut("Debug camera", &mut on, true) {
                        backend::with(|b| b.set_debug_camera(on));
                    }
                }
                ui.menu_item_toggle_no_shortcut("Fly the camera", &mut st.camera.fly, true);
                ui.menu_item_toggle_no_shortcut("Load around the camera", &mut st.camera.load_around, true);
                ui.menu_item_toggle_no_shortcut("Freeze time", &mut st.camera.freeze, true);
            }
            if let Some(mut on) = backend::with(|b| b.primitives_shown()).flatten() {
                if ui.menu_item_toggle_no_shortcut("Primitive models", &mut on, true) {
                    backend::with(|b| b.show_primitives(on));
                }
            }
            for s in backend::with(|b| b.switches()).unwrap_or_default() {
                let mut on = (s.get)();
                if ui.menu_item_toggle_no_shortcut(s.label, &mut on, true) {
                    (s.set)(on);
                }
            }
        });
        match st.unsaved() {
            0 => {}
            1 => ui.text_disabled("1 unsaved change"),
            n => ui.text_disabled(format!("{n} unsaved changes")),
        }
        ui.text_disabled(&st.status);
    });

    // Dockspace over the viewport, the Game window in its central node. The default split is applied only when no layout
    // exists (the user's own docking sticks), or when the Game window is not docked: a layout from before it had one.
    let layout = DockLayout::split(
        DockSplit::Down,
        0.06,
        DockLayout::tabs([&k.tools]),
        DockLayout::split(
            DockSplit::Left,
            0.22,
            DockLayout::tabs([&k.inspector, &k.outliner]),
            DockLayout::split(
                DockSplit::Right,
                0.28,
                DockLayout::tabs([&k.actor, &k.props]),
                DockLayout::tabs([&k.game]),
            ),
        ),
    );
    // The dockspace paints the panels' background over all of it, leaving a hole only for an empty central node: with
    // the Game window there it would cover the picture. The panels draw their own backgrounds.
    let clear = ui.push_style_color(imgui::StyleColor::WindowBg, [0.0, 0.0, 0.0, 0.0]);
    let _ = ui
        .dockspace()
        .flags(DockNodeFlags::PASSTHRU_CENTRAL_NODE)
        .layout(&layout, if st.game_docked == Some(false) { DockLayoutApply::Replace } else { DockLayoutApply::IfMissing })
        .build();
    drop(clear);
    game_window(ui, st, &k.game);

    if st.show_outliner {
        ui.window(&k.outliner).build(|| outliner(ui, st));
    }
    if st.show_props {
        ui.window(&k.props).build(|| properties(ui, st));
    }
    if st.show_inspector {
        ui.window(&k.inspector).build(|| inspector_panel(ui, st));
    }
    if st.show_actor {
        ui.window(&k.actor).build(|| actor_panel::draw(ui, &mut st.document));
    }
    if st.show_fileov {
        ui.window(&k.fileov).build(|| fileoverride_panel(ui, st));
    }
    ui.window(&k.tools).build(|| tools(ui, st));
    st.remember_windows();
}

/// The Game window: where the game's picture is, as Blender's 3D view is an area of its own. The game renders at its shape
/// and is presented into it (present.rs); what the mouse does over it goes to the game.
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
        st.game = [x, y, w, h];
        st.game_hovered = ui.is_window_hovered();
        st.game_docked = Some(ui.is_window_docked());
    });
    drop(padding);
    let [dw, dh] = ui.io().display_size();
    let [x, y, w, h] = st.game;
    let docked = st.game_docked == Some(true) && dw > 0.0 && dh > 0.0;
    super::set_picture_area(docked.then_some([x / dw, y / dh, w / dw, h / dh]));
    #[cfg(target_os = "macos")]
    crate::host::display::screen_shape();
}

/// The camera's controls, centred under the Game window's picture, on one line: smaller wherever it would not fit.
fn camera_hint(ui: &Ui, [x, y, w, h]: [f32; 4], hint: &str) {
    const MARGIN: f32 = 12.0;
    let room = (w - 2.0 * MARGIN).max(1.0);
    let [line, height] = ui.calc_text_size(hint);
    let scale = (room / line).min(1.0);
    let at = [x + (w - line * scale) * 0.5, y + h - MARGIN - height * scale];
    let size = ui.current_font_size() * scale;
    ui.get_foreground_draw_list().add_text_with_font(ui.current_font(), size, at, [1.0, 1.0, 1.0, 0.8], hint, 0.0, None);
}

/// The arrows' colours: x red, y green, z blue, as the game's own axes; and that of the one held.
const ARROWS: [[f32; 4]; 3] = [[1.0, 0.25, 0.25, 1.0], [0.3, 0.9, 0.3, 1.0], [0.35, 0.55, 1.0, 1.0]];
const ARROW_HELD: [f32; 4] = [1.0, 0.85, 0.2, 1.0];

/// The selected object's handles: 1 moves it, 2 turns it, 3 sizes it (with Shift, every way alike).
fn handles(ui: &Ui, st: &mut State) {
    let view = backend::with(|b| b.view()).flatten();
    let selected = st.document.selected().filter(|(_, i)| i.exists_now).map(|(hash, i)| (hash, i.now));
    let (Some(view), Some((hash, now))) = (view, selected) else { return st.gizmo.let_go() };
    let io = ui.io();
    // In the Game window's picture (none yet before the window's first frame).
    let [gx, gy, gw, gh] = st.game;
    if gw <= 0.0 || gh <= 0.0 {
        return st.gizmo.let_go();
    }
    let (size, mouse) = ([gw, gh], [io.mouse_pos()[0] - gx, io.mouse_pos()[1] - gy]);
    let on_screen = |p: [f32; 2]| [p[0] + gx, p[1] + gy];
    if !ui.is_mouse_down(MouseButton::Left) {
        st.gizmo.let_go();
    }
    if !io.want_text_input() {
        for (key, mode) in [(Key::Key1, Mode::Move), (Key::Key2, Mode::Turn), (Key::Key3, Mode::Size)] {
            if ui.is_key_pressed(key) {
                st.gizmo.set_mode(mode);
            }
        }
    }
    if ui.is_mouse_clicked(MouseButton::Left) && st.game_hovered && !io.key_alt() {
        st.gizmo.press(&view, size, &now, mouse);
    }
    if let Some(to) = st.gizmo.apply(&view, size, mouse, io.key_shift()).filter(|t| *t != now) {
        st.document.set(hash, to, true);
    }
    let draw = ui.get_background_draw_list();
    let over = st.game_hovered || st.gizmo.dragging();
    let turning = st.gizmo.mode == Mode::Turn;
    for (handle, color) in st.gizmo.handles(&view, size, &now, mouse).into_iter().zip(ARROWS) {
        let Some(h) = handle else { continue };
        let (color, thick) = if h.held && over { (ARROW_HELD, 5.0) } else { (color, 3.0) };
        for l in h.line.windows(2) {
            draw.add_line(on_screen(l[0]), on_screen(l[1]), color).thickness(thick).build();
        }
        if let Some(end) = h.line.last().filter(|_| !turning).map(|&e| on_screen(e)) {
            if st.gizmo.mode == Mode::Size {
                let corner = |by: f32| [end[0] + by, end[1] + by];
                draw.add_rect(corner(-5.0), corner(5.0), color).filled(true).build();
            } else {
                draw.add_circle(end, 6.0, color).filled(true).build();
            }
        }
    }
}

/// How far the mouse may move in a click (pixels).
const CLICK: f32 = 4.0;

/// A click in the game's picture selects what is there; where there is nothing, nothing any more.
fn click_select(ui: &Ui, st: &mut State, project: &Project) {
    match backend::with(|b| b.picked()).flatten() {
        Some(Some(id)) => {
            let live = backend::live_objects();
            let label = live.iter().find(|o| o.id == id).and_then(|o| o.path.last()).map_or("", |f| f.name.as_str());
            st.document.select(id, label, project);
            st.insp_sel = Some(id);
            st.show_actor = true;
        }
        Some(None) => {
            st.document.deselect();
            st.insp_sel = None;
        }
        None => {}
    }
    let io = ui.io();
    let at = io.mouse_pos();
    if ui.is_mouse_clicked(MouseButton::Left) {
        // With Option held a drag moves a camera.
        st.pressed = (st.game_hovered && !io.key_alt() && !st.gizmo.dragging()).then_some(at);
    }
    if ui.is_mouse_released(MouseButton::Left) {
        let pressed = st.pressed.take().filter(|p| (p[0] - at[0]).hypot(p[1] - at[1]) < CLICK);
        let [x, y, w, h] = st.game;
        if pressed.is_some() && w > 0.0 && h > 0.0 {
            backend::with(|b| b.pick([(at[0] - x) / w * 2.0 - 1.0, 1.0 - (at[1] - y) / h * 2.0]));
        }
    }
}

/// How the free camera is moved, whether the game loads the world around it, and whether the world stands still meanwhile.
struct Camera {
    fly: bool,
    load_around: bool,
    freeze: bool,
    /// It was on at the last frame.
    on: bool,
    /// How many times as fast it flies.
    speed: f32,
}

impl Camera {
    const NEW: Camera = Camera { fly: true, load_around: true, freeze: true, on: false, speed: 1.0 };

    /// Moves the free camera while it is on.
    fn update(&mut self, ui: &Ui, game: [f32; 4], hovered: bool) {
        let on = backend::with(|b| [b.free_camera(), b.debug_camera()].contains(&Some(true))).unwrap_or(false);
        if on {
            // While it steers, the mouse stays where it is.
            let (a, b) = (std::mem::take(&mut *STEERED.lock().unwrap()), ui.io().mouse_delta());
            let by = [a[0] + b[0], a[1] + b[1]];
            let hint = if self.fly { self.flown(ui, by, hovered) } else { self.dragged(ui, by, hovered) };
            camera_hint(ui, game, hint);
            backend::with(|b| b.load_around_camera(self.load_around));
            backend::with(|b| b.freeze(self.freeze));
        } else if self.on {
            backend::with(|b| b.fly_camera(None));
            backend::with(|b| b.load_around_camera(false));
            backend::with(|b| b.freeze(false));
        }
        super::set_steers(on && hovered);
        self.on = on;
    }

    /// The right button turns it, W A S D and Q E move it (Shift: faster), and the wheel changes how fast.
    fn flown(&mut self, ui: &Ui, dragged: [f32; 2], hovered: bool) -> &'static str {
        let io = ui.io();
        let mut flight = backend::Flight::default();
        if !io.want_text_input() && !io.key_ctrl() && !io.key_super() {
            let axis = |plus, minus| ui.is_key_down(plus) as i32 as f32 - ui.is_key_down(minus) as i32 as f32;
            flight.fast = io.key_shift();
            flight.go = [axis(Key::D, Key::A), axis(Key::W, Key::S)];
            flight.rise = axis(Key::E, Key::Q);
        }
        if hovered {
            if ui.is_mouse_down(MouseButton::Right) {
                let [x, y] = dragged;
                flight.turn = [x * TURN, -y * TURN];
            }
            let wheel = io.mouse_wheel();
            let [slowest, fastest] = SPEEDS;
            self.speed = (self.speed * FASTER.powf(wheel)).clamp(slowest, fastest);
        }
        flight.speed = self.speed;
        backend::with(|b| b.fly_camera(Some(flight)));
        "Free camera: right drag looks around, W A S D moves, Q E down and up, Shift faster, scroll sets the speed"
    }

    /// The right button turns it about what it looks at; the middle one, or Shift with the right one or the wheel (for
    /// trackpads), pans; the wheel goes nearer or farther. With Option held, the drags agl's debug camera takes: left
    /// rotates, middle pans, and right, or left and middle together, go nearer or farther.
    fn dragged(&mut self, ui: &Ui, [x, y]: [f32; 2], hovered: bool) -> &'static str {
        backend::with(|b| b.fly_camera(None));
        let io = ui.io();
        if hovered {
            use backend::CameraDrag::{Dolly, Pan, Rotate};
            let drag = |what, by| backend::with(|b| b.drag_camera(what, by));
            let (across, wheel) = (io.mouse_wheel_h(), io.mouse_wheel());
            if io.key_shift() && (across != 0.0 || wheel != 0.0) {
                drag(Pan, [across * SCROLL, -wheel * SCROLL]);
            } else if wheel != 0.0 {
                drag(Dolly, [0.0, wheel * WHEEL]);
            }
            let held = |b| ui.is_mouse_down(b);
            let buttons = (io.key_alt(), held(MouseButton::Left), held(MouseButton::Middle), held(MouseButton::Right));
            let what = match buttons {
                (false, _, _, true) if io.key_shift() => Some(Pan),
                (true, _, _, true) | (true, true, true, _) => Some(Dolly),
                (true, true, ..) | (false, _, _, true) => Some(Rotate),
                (_, _, true, _) => Some(Pan),
                _ => None,
            };
            if let Some(what) = what.filter(|_| x != 0.0 || y != 0.0) {
                drag(what, [x, -y]);
            }
        }
        "Free camera: right drag rotates, scroll moves nearer or farther, Shift with either pans"
    }
}

/// How far the mouse has steered since the last frame.
static STEERED: Mutex<[f32; 2]> = Mutex::new([0.0; 2]);
/// How far a stick is held for a pixel of a drag (it turns the camera a hundredth of a radian).
const TURN: f32 = 0.3;
/// How many times as fast a step of the wheel makes the flying, and how slow and fast it may get.
const FASTER: f32 = 1.15;
const SPEEDS: [f32; 2] = [0.2, 32.0];
/// The drag a notch of the wheel is, nearer or farther.
const WHEEL: f32 = 20.0;
/// And panning: a trackpad's scroll as a drag as long (controls_ui counts 40 points as a notch).
const SCROLL: f32 = 40.0;

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

fn outliner(ui: &Ui, st: &mut State) {
    ui.input_text("Stage", &mut st.path).build();
    if ui.button("Load") {
        st.load();
    }
    ui.same_line();
    if st.doc.is_some() {
        ui.text_disabled(format!("{} actors", st.actors.len()));
    }
    ui.separator();
    ui.input_text("Filter", &mut st.filter).hint("name…").build();
    let needle = st.filter.to_ascii_lowercase();
    for (i, name) in st.actors.iter().enumerate() {
        if !needle.is_empty() && !name.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        if ui.selectable_config(format!("{name}##{i}")).selected(st.selected == Some(i)).build() {
            st.selected = Some(i);
        }
    }
}

fn properties(ui: &Ui, st: &mut State) {
    let Some(sel) = st.selected else {
        ui.text_disabled("Select an entry in the Map file window.");
        return;
    };
    if st.loaded_sel != Some(sel) {
        st.read_srt(sel);
    }
    let name = st.actors.get(sel).cloned().unwrap_or_default();
    ui.text(name);
    ui.separator();
    // One item width for every field so Translate/Rotate/Scale and the Dynamic params share a column; a negative
    // width reserves label space on the right and tracks the panel width.
    let _iw = ui.push_item_width(-160.0);
    let mut changed = false;
    changed |= vec3(ui, "Translate", &mut st.srt[0]);
    changed |= vec3(ui, "Rotate", &mut st.srt[1]);
    changed |= vec3(ui, "Scale", &mut st.srt[2]);
    if changed {
        st.write_srt(sel);
    }
    // Identity (read-only).
    if let Some(actor) = st.actor_ref(sel) {
        if let Some(h) = actor.get("Hash").and_then(byml_u64) {
            ui.text_disabled(format!("Hash {h:#018x}"));
        }
        if let Some(h) = actor.get("SRTHash").and_then(byml_u64) {
            ui.same_line();
            ui.text_disabled(format!("SRTHash {h:#010x}"));
        }
    }
    // Per-instance parameters (Dynamic), editable by type; nested values (dict/array/binary) are read-only.
    let params = st.dynamic_params(sel);
    if !params.is_empty() {
        ui.separator();
        ui.text_disabled(format!("Dynamic ({} params)", params.len()));
        for (key, val) in &params {
            if let Some(new) = dynamic_widget(ui, key, val) {
                st.set_dynamic(sel, key, new);
            }
        }
    }
}

/// The tools along the bottom: what the handles do, and how the world is held.
fn tools(ui: &Ui, st: &mut State) {
    for (label, mode, key) in [("Move", Mode::Move, "1"), ("Turn", Mode::Turn, "2"), ("Size", Mode::Size, "3")] {
        if ui.radio_button_bool(format!("{label} ({key})"), st.gizmo.mode == mode) {
            st.gizmo.set_mode(mode);
        }
        ui.same_line();
    }
    ui.text_disabled("|");
    ui.same_line();
    if backend::with(|b| b.free_camera()).flatten().is_some() {
        ui.checkbox("Freeze time", &mut st.camera.freeze);
        ui.same_line();
    }
    if let Some(mut on) = backend::with(|b| b.primitives_shown()).flatten() {
        if ui.checkbox("Show areas", &mut on) {
            backend::with(|b| b.show_primitives(on));
        }
    }
}

fn inspector_panel(ui: &Ui, st: &mut State) {
    if !backend::is_registered() {
        ui.text_disabled("No live backend for this game yet.");
        return;
    }
    // What was changed since the last save, to go back to.
    let changed: Vec<(u64, String)> = st.document.changed_items().map(|i| (i.id, i.label.clone())).collect();
    if !changed.is_empty() {
        if let Some(_node) = ui.tree_node(format!("Changed ({})###changed", changed.len())) {
            let project = Project::current(&st.mod_name);
            for (id, label) in &changed {
                if ui.selectable_config(format!("{label}###ch{id:x}")).selected(st.insp_sel == Some(*id)).build() {
                    st.insp_sel = Some(*id);
                    st.document.select(*id, label, &project);
                    st.show_actor = true;
                }
            }
        }
        ui.separator();
    }
    let live = backend::live_objects();
    if !Arc::ptr_eq(&live, &st.insp) {
        st.insp = live;
        let chosen = std::mem::take(&mut st.env_scenes);
        st.env_scenes = backend::with(|b| b.env_sets())
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, _, sets, _)| !sets.is_empty())
            .map(|(id, label, sets, active)| {
                let active = active.and_then(|a| sets.iter().position(|&(i, _)| i == a)).unwrap_or(0);
                // What was chosen stays, until the scene switches.
                let before = chosen.iter().find(|c| c.0 == id && c.2 == sets && c.4 == active);
                let choice = before.map_or(active, |c| c.3);
                (id, label, sets, choice, active)
            })
            .collect();
    }
    // Each scene's environment: switch it to one of its env sets, as the game does.
    for (scene, label, sets, choice, _) in &mut st.env_scenes {
        let names: Vec<&str> = sets.iter().map(|(_, n)| n.as_str()).collect();
        ui.combo_simple_string(format!("{label} environment##env{scene}"), choice, &names);
        ui.same_line();
        if ui.button(format!("Apply##env{scene}")) {
            if let Some(&(index, _)) = sets.get(*choice) {
                let scene = *scene;
                backend::with(|b| b.apply_env_set(scene, index));
            }
        }
    }
    if st.insp.is_empty() {
        let s = backend::with(|b| b.status()).unwrap_or_default();
        ui.text_disabled(if s.is_empty() { "No objects." } else { s.as_str() });
        return;
    }
    ui.input_text("Find##insp", &mut st.insp_filter).hint("name…").build();
    let needle = st.insp_filter.to_lowercase();
    let named = |o: &&backend::EditorObject| {
        needle.is_empty()
            || o.label.to_lowercase().contains(&needle)
            || o.path.iter().flat_map(|f| f.known_as.iter().chain([&f.name])).any(|n| n.to_lowercase().contains(&needle))
    };
    let shown: Vec<&backend::EditorObject> = st.insp.iter().filter(named).collect();
    let before = st.insp_sel;
    // The selected object's fields sit under the tree, past a bar that can be dragged; an actor's are in its own window.
    let details = st.insp.iter().any(|o| Some(o.id) == before && o.kind != "Actor");
    let height = ui.content_region_avail()[1];
    let tree = if details { (height * st.insp_split).max(60.0) } else { 0.0 };
    ui.child_window("insp_tree").size([0.0, tree]).build(ui, || object_tree(ui, &shown, 0, !needle.is_empty(), &mut st.insp_sel));
    let selected = st.insp.iter().find(|o| Some(o.id) == st.insp_sel);
    if let Some(selected) = selected.filter(|o| st.insp_sel != before && o.kind == "Actor") {
        let kind = selected.path.last().map_or("", |f| f.name.as_str());
        st.document.select(selected.id, kind, &Project::current(&st.mod_name));
        st.show_actor = true;
    }
    if !details {
        return;
    }
    ui.invisible_button("insp_bar", [ui.content_region_avail()[0].max(1.0), 8.0]);
    if ui.is_item_active() && height > 0.0 {
        st.insp_split = (st.insp_split + ui.io().mouse_delta()[1] / height).clamp(0.1, 0.9);
    }
    if ui.is_item_hovered() || ui.is_item_active() {
        ui.set_mouse_cursor(Some(imgui::MouseCursor::ResizeNS));
    }
    ui.child_window("insp_fields").size([0.0, 0.0]).build(ui, || {
        if let Some(id) = before {
            inspector_fields(ui, id);
        }
    });
}

fn inspector_fields(ui: &Ui, id: u64) {
    ui.separator();
    for f in backend::with(|b| b.fields(id)).unwrap_or_default() {
        // The game editor's label where known, with the parameter's own name after it.
        let title = match &f.label {
            Some(l) if *l != f.name => format!("{l} ({})", f.name),
            _ => f.name.clone(),
        };
        match f.value {
            FieldValue::Bool(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Int(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Float(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Vec3(v) => ui.text(format!("{title}: [{}, {}, {}]", v[0], v[1], v[2])),
            FieldValue::Text(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Opaque(v) => ui.text_disabled(format!("{title}: {v}")),
        }
        if let Some((lo, hi)) = f.range {
            ui.same_line();
            ui.text_disabled(format!("[{lo} .. {hi}]"));
        }
    }
}

/// The objects as a tree of their folders. `objs` is a run of objects sharing their first `depth` folders; `open`
/// has them all open; `sel` is the selected object's id.
fn object_tree(ui: &Ui, objs: &[&backend::EditorObject], depth: usize, open: bool, sel: &mut Option<u64>) {
    let mut i = 0;
    while i < objs.len() {
        let Some(folder) = objs[i].path.get(depth) else {
            let o = objs[i];
            let at = ui.cursor_screen_pos();
            let label = format!("{}{}###{:x}", icon_pad(ui, &o.icon), o.label, o.id);
            if ui.selectable_config(label).selected(*sel == Some(o.id)).build() {
                *sel = Some(o.id);
            }
            draw_icon(ui, &o.icon, at);
            i += 1;
            continue;
        };
        let end = i + objs[i..].iter().take_while(|o| o.path.get(depth) == Some(folder)).count();
        let at = ui.cursor_screen_pos();
        if open {
            ui.set_next_item_open(true);
        }
        // The id leaves the count out: a folder stays open when it changes.
        let pad = icon_pad(ui, &folder.icon);
        let name = match &folder.known_as {
            Some(known_as) => format!("{known_as}, {}", folder.name),
            None => folder.name.clone(),
        };
        let node = ui.tree_node(format!("{pad}{name} ({})###{}", end - i, folder.name));
        draw_icon(ui, &folder.icon, [at[0] + ui.tree_node_to_label_spacing(), at[1]]);
        if let Some(_node) = node {
            object_tree(ui, &objs[i..end], depth + 1, open, sel);
        }
        i = end;
    }
}

/// Label space left for an icon drawn in front of the text: spaces covering the icon (one line height) and a gap.
fn icon_pad(ui: &Ui, icon: &Option<String>) -> String {
    if icon.is_none() {
        return String::new();
    }
    let space = ui.calc_text_size(" ")[0].max(1.0);
    " ".repeat((ui.text_line_height() * 1.4 / space).ceil() as usize)
}

/// Draw one of the game editor's icons (by the game's icon name) at the start of a text line at `at`.
fn draw_icon(ui: &Ui, icon: &Option<String>, at: [f32; 2]) {
    let Some(icon) = icon else { return };
    let h = ui.text_line_height();
    let color = |name: &str| -> Option<[f32; 4]> {
        Some(match name {
            "RED" => [0.90, 0.25, 0.25, 1.0],
            "ORENGE" | "ORANGE" => [0.95, 0.55, 0.15, 1.0],
            "YELLOW" => [0.95, 0.85, 0.20, 1.0],
            "PURPLE" => [0.65, 0.35, 0.85, 1.0],
            "BLUE" => [0.30, 0.55, 0.95, 1.0],
            "GREEN" => [0.30, 0.80, 0.40, 1.0],
            _ => return None,
        })
    };
    let dl = ui.get_window_draw_list();
    if let Some(c) = icon.strip_prefix("CIRCLE_").and_then(color) {
        dl.add_circle([at[0] + h * 0.5, at[1] + h * 0.5], h * 0.32, c).filled(true).build();
    } else if let Some(c) = icon.strip_prefix("FOLDER_").and_then(color) {
        dl.add_rect([at[0] + h * 0.1, at[1] + h * 0.3], [at[0] + h * 0.5, at[1] + h * 0.45], c).filled(true).build();
        dl.add_rect([at[0] + h * 0.1, at[1] + h * 0.4], [at[0] + h * 0.95, at[1] + h * 0.85], c).filled(true).build();
    }
}

fn fileoverride_panel(ui: &Ui, st: &mut State) {
    ui.text_disabled("Replace a RomFS file with one from disk.");
    ui.input_text("RomFS path", &mut st.fo_target).hint("Pack/Actor/…").build();
    ui.input_text("Source file", &mut st.fo_source).hint("/absolute/path").build();
    if ui.button("Stage override") {
        let target = st.fo_target.trim().trim_start_matches('/').to_string();
        if target.is_empty() {
            st.status = "enter a RomFS path".to_string();
            return;
        }
        match std::fs::read(st.fo_source.trim()) {
            Ok(bytes) => {
                let rel = format!("romfs/{target}");
                let n = bytes.len();
                st.out.set(rel.clone(), bytes);
                st.status = format!("{rel}: {n} bytes, not saved yet");
            }
            Err(e) => st.status = format!("could not read '{}': {e}", st.fo_source.trim()),
        }
    }
    ui.separator();
    ui.input_text("Mod name", &mut st.mod_name).build();
}

/// Read a BYML value as a u64 for display (Hash/SRTHash may be stored as u64 or u32).
pub(super) fn byml_u64(b: &Byml) -> Option<u64> {
    match b {
        Byml::U64(v) => Some(*v),
        Byml::U32(v) => Some(*v as u64),
        Byml::I32(v) => Some(*v as u32 as u64),
        _ => None,
    }
}

/// A short one-line display of a scalar BYML value (for the read-only Dynamic param list).
fn fmt_scalar(b: &Byml) -> String {
    match b {
        Byml::Null => "null".to_string(),
        Byml::Bool(v) => v.to_string(),
        Byml::I32(v) => v.to_string(),
        Byml::U32(v) => v.to_string(),
        Byml::I64(v) => v.to_string(),
        Byml::U64(v) => format!("{v:#x}"),
        Byml::F32(v) => format!("{v}"),
        Byml::F64(v) => format!("{v}"),
        Byml::String(s) => s.clone(),
        Byml::Binary(b) => format!("<{} bytes>", b.len()),
        Byml::Array(a) => format!("[{} items]", a.len()),
        Byml::Dict(m) => format!("{{{} fields}}", m.len()),
    }
}

/// Three f32 inputs on one line with a label; returns whether any changed.
fn vec3(ui: &Ui, label: &str, v: &mut [f32; 3]) -> bool {
    ui.drag_float3(label, v)
}

/// An editable widget for one field of a map entry: a branch for a dictionary or a list (other than a 3-float vector),
/// holding a widget for each of its values; returns the field's new value iff the user changed something in it.
pub(super) fn field_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
    let vector = |a: &[Byml]| a.len() == 3 && a.iter().all(|x| matches!(x, Byml::F32(_)));
    match val {
        Byml::Dict(d) => {
            let _id = ui.push_id(key);
            let _open = ui.tree_node(format!("{key} ({})", d.len()))?;
            let mut out = None;
            for (k, v) in d {
                if let Some(to) = field_widget(ui, k, v) {
                    let mut d = d.clone();
                    d.insert(k.clone(), to);
                    out = Some(Byml::Dict(d));
                }
            }
            out
        }
        Byml::Array(a) if !vector(a) => {
            let _id = ui.push_id(key);
            let _open = ui.tree_node(format!("{key} [{}]", a.len()))?;
            let mut out = None;
            for (i, v) in a.iter().enumerate() {
                let _id = ui.push_id(i as i32);
                if let Some(to) = field_widget(ui, &i.to_string(), v) {
                    let mut a = a.to_vec();
                    a[i] = to;
                    out = Some(Byml::Array(a));
                }
            }
            out
        }
        _ => dynamic_widget(ui, key, val),
    }
}

/// An editable widget for one Dynamic parameter, by its BYML type; returns the new value iff the user changed it.
/// Scalars namespace their widget id with `##dyn` (so the visible label stays the key); nested values are read-only.
pub(super) fn dynamic_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
    let id = |k: &str| format!("{k}##dyn");
    match val {
        Byml::Bool(b) => {
            let mut v = *b;
            ui.checkbox(id(key), &mut v).then(|| Byml::Bool(v))
        }
        Byml::F32(f) => {
            let mut v = *f;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::F32(v))
        }
        Byml::F64(f) => {
            let mut v = *f;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::F64(v))
        }
        Byml::I32(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::I32(v))
        }
        Byml::U32(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::U32(v))
        }
        Byml::I64(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::I64(v))
        }
        Byml::U64(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::U64(v))
        }
        Byml::String(s) => {
            let mut v = s.clone();
            ui.input_text(id(key), &mut v).build().then(|| Byml::String(v))
        }
        // A 3-float array (an offset / colour / euler triple): a vec3 input. vec3 shows the label verbatim, so pass the
        // bare key (collisions with the SRT inputs above would need a Dynamic param literally named Translate/Rotate/Scale).
        Byml::Array(a) if a.len() == 3 && a.iter().all(|x| matches!(x, Byml::F32(_))) => {
            let mut v = [a[0].as_f32()?, a[1].as_f32()?, a[2].as_f32()?];
            vec3(ui, key, &mut v)
                .then(|| Byml::Array(vec![Byml::F32(v[0]), Byml::F32(v[1]), Byml::F32(v[2])]))
        }
        other => {
            ui.bullet_text(format!("{key} = {}", fmt_scalar(other)));
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Map (bcett) state logic — drives the validated File-plane pipeline (editor::bcett).
// ---------------------------------------------------------------------------

/// What the game did for the File plane.
enum Done {
    /// A map file opened (its path), with what was staged then.
    Opened(String, Result<(Byml, ModBuilder), String>),
    /// What was saved (the document as written), and the map files the running game could not be given.
    Saved(Result<(Document, Vec<String>), String>),
}

impl State {
    fn load(&mut self) {
        self.read_map(self.path.clone());
    }

    /// Has the game read the map file `path`, as it is to be saved; what was changed in the one loaded before is staged
    /// first, as it is still to be saved.
    fn read_map(&mut self, path: String) {
        if self.pending.is_some() {
            return;
        }
        let changed = self.doc.clone().filter(|_| self.doc_changed).map(|d| (self.doc_path.clone(), d));
        let (mut out, project) = (self.out.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        super::game_thread::post(move || {
            let opened = (|| {
                if let Some((file, doc)) = &changed {
                    bcett::stage(&mut out, &project, file, doc).map_err(|e| format!("Not loaded: {e}"))?;
                }
                Ok((bcett::open(&out, &project, &path).map_err(|e| format!("load failed: {e}"))?, out))
            })();
            let _ = done.send(Done::Opened(path, opened));
        });
        self.pending = Some(answer);
    }

    /// Takes in what the game has done.
    fn take_done(&mut self) {
        let Some(done) = self.pending.as_ref().and_then(|p| p.try_recv().ok()) else { return };
        self.pending = None;
        match done {
            Done::Opened(path, Ok((doc, out))) => {
                self.out = out;
                self.doc_changed = false;
                self.loaded_sel = None;
                self.actors = doc
                    .get("Actors")
                    .and_then(Byml::as_array)
                    .map(|a| {
                        a.iter()
                            .enumerate()
                            .map(|(i, x)| {
                                x.get("Gyaml")
                                    .and_then(Byml::as_str)
                                    .map(str::to_string)
                                    .unwrap_or_else(|| format!("actor {i}"))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.selected = (!self.actors.is_empty()).then_some(0);
                self.doc = Some(doc);
                self.doc_path = path;
            }
            Done::Opened(_, Err(e)) => self.status = e,
            Done::Saved(Ok((written, missing))) => {
                self.out.clear();
                self.doc_changed = false;
                self.document.saved_as(&written);
                self.status = if missing.is_empty() {
                    "Saved.".to_string()
                } else {
                    format!("Saved, but the running game was not given {}.", missing.join(", "))
                };
                if self.doc.is_some() {
                    self.read_map(self.doc_path.clone());
                }
            }
            Done::Saved(Err(e)) => self.status = format!("Not saved: {e}"),
        }
    }

    fn actor_ref(&self, sel: usize) -> Option<&Byml> {
        self.doc.as_ref()?.get("Actors")?.as_array()?.get(sel)
    }

    fn vec3_field(&self, sel: usize, key: &str) -> [f32; 3] {
        let get = || -> Option<[f32; 3]> {
            let a = self.doc.as_ref()?.get("Actors")?.as_array()?.get(sel)?.get(key)?.as_array()?;
            Some([a.first()?.as_f32()?, a.get(1)?.as_f32()?, a.get(2)?.as_f32()?])
        };
        get().unwrap_or([0.0; 3])
    }

    fn read_srt(&mut self, sel: usize) {
        self.srt = [
            self.vec3_field(sel, "Translate"),
            self.vec3_field(sel, "Rotate"),
            self.vec3_field(sel, "Scale"),
        ];
        self.loaded_sel = Some(sel);
    }

    fn write_srt(&mut self, sel: usize) {
        let srt = self.srt;
        let Some(Byml::Dict(root)) = self.doc.as_mut() else { return };
        let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return };
        let Some(Byml::Dict(a)) = actors.get_mut(sel) else { return };
        for (key, v) in [("Translate", srt[0]), ("Rotate", srt[1]), ("Scale", srt[2])] {
            a.insert(key.to_string(), Byml::Array(vec![Byml::F32(v[0]), Byml::F32(v[1]), Byml::F32(v[2])]));
        }
        self.doc_changed = true;
    }

    /// The selected actor's Dynamic parameters (key, value), cloned for the UI to edit against. Empty if the actor has
    /// no Dynamic dict. BTreeMap order (sorted by key) matches how they are written back.
    fn dynamic_params(&self, sel: usize) -> Vec<(String, Byml)> {
        self.actor_ref(sel)
            .and_then(|a| a.get("Dynamic"))
            .and_then(Byml::as_dict)
            .map(|d| d.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }

    /// Write one edited Dynamic parameter back into the document (updates an existing key in place).
    fn set_dynamic(&mut self, sel: usize, key: &str, value: Byml) {
        let Some(Byml::Dict(root)) = self.doc.as_mut() else { return };
        let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return };
        let Some(Byml::Dict(a)) = actors.get_mut(sel) else { return };
        let Some(Byml::Dict(dynamic)) = a.get_mut("Dynamic") else { return };
        dynamic.insert(key.to_string(), value);
        self.doc_changed = true;
    }

    /// How much there is to save: changed actors, the changed map file and files to write.
    fn unsaved(&self) -> usize {
        self.document.unsaved() + self.doc_changed as usize + self.out.len()
    }

    /// Has the game write everything changed into the mod.
    fn save(&mut self) {
        if self.unsaved() == 0 {
            self.status = "Not saved: nothing was changed".to_string();
            return;
        }
        if self.pending.is_some() {
            return;
        }
        let changed = self.doc.clone().filter(|_| self.doc_changed).map(|d| (self.doc_path.clone(), d));
        let (mut out, document, project) = (self.out.clone(), self.document.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        super::game_thread::post(move || {
            let saved = (|| {
                // The map file first: the actors' changes go into it where it is theirs.
                if let Some((file, doc)) = &changed {
                    bcett::stage(&mut out, &project, file, doc)?;
                }
                document.stage(&mut out, &project)?;
                project.save(&out)?;
                let missing = bcett::show(&project, &out, &|file, size| {
                    backend::with(|b| b.allow_file_size(file, size)).unwrap_or(false)
                });
                Ok((document, missing))
            })();
            let _ = done.send(Done::Saved(saved));
        });
        self.pending = Some(answer);
    }
}

// ---------------------------------------------------------------------------
// Input: queued events applied to the overlay's Dear ImGui io (Presentation Thread, before the frame).
// ---------------------------------------------------------------------------

pub fn apply_input(io: &mut Io) {
    for ev in super::drain_input() {
        match ev {
            InputEvent::MousePos(x, y) => {
                let [w, h] = io.display_size();
                io.add_mouse_pos_event([x * w, y * h]);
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
                let mut steered = STEERED.lock().unwrap();
                *steered = [steered[0] + x * w, steered[1] + y * h];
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

/// macOS virtual key codes for the keys Dear ImGui's widgets use (mirrors host/ui/window.rs::key_for).
fn key_for(code: u16) -> Option<Key> {
    Some(match code {
        48 => Key::Tab,
        18 => Key::Key1,
        19 => Key::Key2,
        20 => Key::Key3,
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
        7 => Key::X,
        16 => Key::Y,
        6 => Key::Z,
        _ => return None,
    })
}
