// The map editor's tools in the workspace (host/workspace): its windows and the tabs they are laid out in, its menus (the mod
// being made, File, Edit, and the camera's in View), and what it does each frame: the selection, the
// free camera, the handles and clicks in the game's picture. Map file and Map file entry edit a map file as a whole;
// the Outliner lists the live objects (ModuleSystemEditor reads them), and Details edits the one selected there or in the game (through
// the Document).

use crate::profile::libs::sead::transform;
use std::sync::{Arc, Mutex, OnceLock};

use dear_imgui_rs as imgui;
use imgui::{Key, MouseButton, TabItemFlags, Ui};

use crate::host::workspace::{Game, Side, Tab, Tools, Window};

use super::actor_panel;
use super::changes_panel;
use super::objects::{self, FieldValue};
use crate::profile::engines::modulesystem::engine::banc::bcett;
use super::document::Document;
use super::gizmo::{Gizmo, Mode, Part, Shape, Snap};
use super::journal::Journal;
use crate::profile::libs::byaml::byml::Byml;
use crate::horizon::fs::mod_writer::{self, ModBuilder, Project, DEFAULT_MOD};


struct State {
    /// The game's window as of the last frame: its area (pixels: x, y, width, height) and whether the mouse is over it.
    game: [f32; 4],
    game_hovered: bool,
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
    /// The mod to be edited from the next start on, where another was chosen after changes were made.
    next_mod: Option<String>,
    /// Something was changed since the start: it is the present mod's.
    edited: bool,
    /// Whether the mod to edit is still to be asked for, and the name being typed for a new one.
    ask_mod: bool,
    new_mod: String,
    /// The name a stage is saved under as a new stage.
    new_stage: String,
    status: String,
    // Inspector (live objects).
    insp: Arc<Vec<objects::EditorObject>>,
    /// The selected object's id.
    insp_sel: Option<u64>,
    insp_filter: String,
    /// Where the mouse was pressed in the game's picture, for a click there.
    pressed: Option<[f32; 2]>,
    /// What is at the place pressed, looked for from the press on: (what was found once it is known, the press ended
    /// as a click). Applied once both are known; a drag drops it.
    press_pick: Option<(Option<Option<objects::Picked>>, bool)>,
    /// The rail point under the mouse when it was pressed: (map file, rail, point).
    press_point: Option<(String, u64, usize, Option<super::document::HandleEnd>)>,
    /// Whether the rails of the map files read are drawn.
    show_rails: bool,
    /// This frame's click ended a keyboard transform (it selects nothing).
    modal_click: bool,
    /// Where the middle button went down during a keyboard transform (it picks the axis while held).
    pick_from: Option<[f32; 2]>,
    /// The Visibility window's search.
    vis_filter: String,
    /// What the Details window shows.
    details: Details,
    document: Document,
    /// The Details window's.
    selected_panel: actor_panel::Panel,
    /// What the game is doing for the Outliner's map file (it loads and saves the map files): its answer, when it has one.
    pending: Option<std::sync::mpsc::Receiver<Done>>,
    /// What the save being made took: the files to write and the map file, if it was changed.
    saving: Option<(ModBuilder, Option<Byml>)>,
    journal: Journal,
    gizmo: Gizmo,
    camera: Camera,
    /// Scenes whose environment can be switched, with the env set chosen in each one's combo and the active one.
    env_scenes: Vec<(u64, String, Vec<(u32, String)>, usize, usize)>,
    /// The Files window.
    assets: super::assets_panel::Panel,
    documents: super::documents::Documents,
    documents_panel: super::documents_panel::Panel,
    /// The documents' changes a save on its way writes.
    saving_documents: Vec<super::documents::Change>,
    /// The Add actor window.
    palette: super::palette::Panel,
    /// The Actor parameters window.
    params: crate::profile::engines::modulesystem::engine::actor::actor_params::Panel,
    systems: super::systems::Panel,
    /// The Changes window.
    /// The Outliner is to show the map file that was opened.
    show_map_file: bool,
    /// The game is to start again once what is being saved is.
    test_when_saved: bool,
    changes: changes_panel::Panel,
    // File Override.
}

impl Default for State {
    fn default() -> Self {
        State {
            game: [0.0; 4],
            game_hovered: false,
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
            mod_name: mod_writer::chosen().unwrap_or_else(|| DEFAULT_MOD.to_string()),
            next_mod: None,
            edited: false,
            ask_mod: mod_writer::chosen().is_none() && !crate::settings::get().display.headless,
            new_mod: String::new(),
            new_stage: String::new(),
            status: String::new(),
            insp: Arc::default(),
            insp_sel: None,
            insp_filter: String::new(),
            pressed: None,
            press_pick: None,
            press_point: None,
            show_rails: true,
            modal_click: false,
            pick_from: None,
            vis_filter: String::new(),
            details: Details::Selection,
            document: Document::default(),
            selected_panel: Default::default(),
            pending: None,
            saving: None,
            journal: Journal::default(),
            gizmo: Gizmo::default(),
            assets: Default::default(),
            documents: Default::default(),
            documents_panel: Default::default(),
            saving_documents: Vec::new(),
            palette: Default::default(),
            params: Default::default(),
            systems: Default::default(),
            changes: Default::default(),
            show_map_file: false,
            test_when_saved: false,
            camera: Camera::NEW,
            env_scenes: Vec::new(),
        }
    }
}


fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State::default()))
}

/// The map editor's tools, as the workspace shows them.
static TOOLS: Tools = Tools {
    windows: &[
        Window { id: "ed_world", title: "Outliner", side: Side::Left, draw: |ui, _| with(|st| outliner(ui, st)) },
        Window { id: "ed_visibility", title: "Visibility", side: Side::Left, draw: |ui, _| with(|st| visibility(ui, st)) },
        Window { id: "ed_collision", title: "Collision", side: Side::Left, draw: |ui, _| collision(ui) },
        Window { id: "ed_terrain", title: "Terrain", side: Side::Left, draw: |ui, _| with(|st| terrain(ui, st)) },
        Window { id: "ed_navmesh", title: "Navmesh", side: Side::Left, draw: |ui, _| navmesh(ui) },
        Window { id: "ed_systems", title: "Systems", side: Side::Left, draw: |ui, _| with(|st| st.systems.draw(ui)) },
        Window { id: "ed_selected", title: "Details", side: Side::Right, draw: |ui, _| with(|st| selected_window(ui, st)) },
        Window { id: "ed_actor", title: "Actor", side: Side::Right, draw: |ui, _| with(|st| st.params.draw(ui)) },
        Window { id: "ed_asset_view", title: "Documents", side: Side::Right, draw: |ui, _| with(|st| documents(ui, st)) },
        Window { id: "ed_palette", title: "Add actor", side: Side::Bottom, draw: |ui, game| with(|st| new_actor(ui, st, game)) },
        Window { id: "ed_assets", title: "Files", side: Side::Bottom, draw: |ui, _| with(|st| assets(ui, st)) },
        Window { id: "ed_changes", title: "Changes", side: Side::Bottom, draw: |ui, _| with(|st| changes(ui, st)) },
        Window { id: "ed_problems", title: "Problems", side: Side::Bottom, draw: |ui, _| with(|st| problems(ui, st)) },
        Window { id: AI_GRAPH, title: "AI graph", side: Side::Bottom, draw: |ui, _| with(|st| ai_graph_window(ui, st)) },
        Window { id: "ed_event_flow", title: "Event flow", side: Side::Bottom, draw: |ui, _| crate::profile::engines::modulesystem::engine::event::event_flow::draw(ui) },
    ],
    tabs: &[
        Tab {
            id: "map",
            title: "Map",
            windows: &[
                ("ed_world", Side::Left, true),
                ("ed_selected", Side::Right, true),
                ("ed_palette", Side::Bottom, true),
                ("ed_changes", Side::Bottom, true),
                ("ed_problems", Side::Bottom, true),
            ],
            left: 0.2,
            right: 0.24,
            bottom: 0.26,
        },
        Tab {
            id: "terrain",
            title: "Terrain",
            windows: &[("ed_terrain", Side::Left, true), ("ed_changes", Side::Bottom, false)],
            left: 0.26,
            right: 0.22,
            bottom: 0.2,
        },
        Tab {
            id: "logic",
            title: "Logic",
            windows: &[
                ("ed_world", Side::Left, true),
                ("ed_selected", Side::Right, true),
                (AI_GRAPH, Side::Bottom, true),
                ("ed_event_flow", Side::Bottom, true),
            ],
            left: 0.18,
            right: 0.2,
            bottom: 0.5,
        },
        Tab {
            id: "files",
            title: "Files",
            windows: &[
                ("ed_assets", Side::Left, true),
                ("ed_actor", Side::Right, true),
                ("ed_asset_view", Side::Right, true),
                ("ed_changes", Side::Bottom, false),
            ],
            left: 0.4,
            right: 0.28,
            bottom: 0.22,
        },
        Tab {
            id: "debug",
            title: "Debug",
            windows: &[
                ("ed_systems", Side::Left, true),
                ("ed_collision", Side::Left, true),
                ("ed_navmesh", Side::Left, true),
                ("ed_visibility", Side::Left, true),
                ("ed_selected", Side::Right, true),
            ],
            left: 0.24,
            right: 0.22,
            bottom: 0.2,
        },
    ],
    menus: |ui| with(|st| menus(ui, st)),
    view: |ui| with(|st| view(ui, st)),
    status: |ui| with(|st| status(ui, st)),
    toolbar: |ui| with(|st| tools(ui, st)),
    frame: |ui, game| with(|st| frame(ui, st, game)),
    focus: |on| if on { super::session::enter() } else { super::session::leave() },
};

/// The Terrain window; Save to mod saves everything changed, the terrain with it.
fn terrain(ui: &Ui, st: &mut State) {
    if crate::profile::engines::modulesystem::terrain::sculpt_panel::draw(ui) {
        st.save();
    }
}

/// The Add actor window.
fn new_actor(ui: &Ui, st: &mut State, game: &crate::host::workspace::Game) {
    let project = Project::current(&st.mod_name);
    st.palette.draw(ui, &mut st.document, &project, game);
}

/// The AI graph window's id.
pub const AI_GRAPH: &str = "ed_ai_graph";

/// The AI graph window: of the selected actor, a map entry's or one the game spawned.
fn ai_graph_window(ui: &Ui, st: &mut State) {
    let actor = st.document.runtime().or_else(|| {
        let (_, item) = st.document.selected()?;
        crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor(item.id).actor()
    });
    crate::profile::engines::modulesystem::engine::ai::ai_graph::draw(ui, actor);
}

/// The Details window; a link's entry it selects is selected in the Outliner too.
fn selected_window(ui: &Ui, st: &mut State) {
    match st.details {
        Details::Selection => {}
        // Read only while the game has it.
        Details::Object(id) => match objects::live_objects().iter().find(|o| o.id == id) {
            Some(o) => {
                ui.text(&o.label);
                ui.separator();
                return inspector_fields(ui, id);
            }
            None => st.details = Details::Selection,
        },
        Details::Entry => return properties(ui, st),
    }
    let project = Project::current(&st.mod_name);
    if let Some(id) = actor_panel::draw(ui, &mut st.selected_panel, &mut st.document, &project) {
        st.insp_sel = Some(id);
    }
    if let Some(name) = st.selected_panel.open_type.take() {
        st.params.open(&name);
        crate::host::workspace::show("ed_actor");
    }
}

/// What the Details window shows: the selection, an object of the Outliner that is not an actor, or the entry chosen in the
/// Outliner's map file.
#[derive(Clone, Copy)]
enum Details {
    Selection,
    Object(u64),
    Entry,
}

/// Has the Details window show `what`, and opens it.
fn show_details(st: &mut State, what: Details) {
    st.details = what;
    crate::host::workspace::open("ed_selected");
}

/// Puts the map editor's tools in the workspace.
pub fn register() {
    crate::host::workspace::register(&TOOLS);
}

fn with(f: impl FnOnce(&mut State)) {
    f(&mut state().lock().unwrap());
}

/// Each frame, before the windows: the document, the journal, the selection, the keyboard's shortcuts, edit mode, the
/// free camera, and the handles and clicks in the game's picture.
fn frame(ui: &Ui, st: &mut State, game: &Game) {
    crate::profile::engines::modulesystem::engine::model::model_view::ui_frame();
    // Where the picture is drawn in the Game window (inside the bars of a game that keeps its own shape).
    (st.game, st.game_hovered) = (crate::host::workspace::picture_rect(game.area), game.hovered);
    // A drag ends when no widget is held any more. Dear ImGui reports Cmd as Ctrl on a Mac.
    if !ui.is_any_item_active() && !st.gizmo.dragging() {
        st.document.finish_drag();
    }
    st.document.update();
    st.take_done();
    st.edited |= st.unsaved() > 0;
    ask_mod(ui, st);
    let project = Project::current(&st.mod_name);
    if let Err(e) = st.journal.update(&mut st.document, &project) {
        st.status = format!("Changes are not kept: {e}");
    }
    let selected = st.document.selected().map(|(hash, item)| (item.id, hash));
    super::with(|b| b.mark_selected(selected));
    super::debug_draw::show_rails(if st.show_rails { drawn_rails(&st.document) } else { Vec::new() });
    if let Some(gone) = super::picking::take_gone() {
        st.document.forget_runtime(gone);
    }
    super::with(|b| b.mark_runtime(st.document.runtime()));
    let io = ui.io();
    line_thickness_keys(ui);
    if (io.key_ctrl() || io.key_super()) && !io.want_text_input() && !ui.is_any_item_active() {
        if ui.is_key_pressed(Key::Z) {
            if crate::profile::engines::modulesystem::terrain::sculpt_panel::active() && crate::profile::engines::modulesystem::terrain::sculpt::output().strokes > 0 {
                crate::profile::engines::modulesystem::terrain::sculpt::undo();
            } else if io.key_shift() {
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
    // (Not during a keyboard transform, as Blender's: there the middle button picks the axis.)
    let steer = st.game_hovered && st.gizmo.modal.is_none();
    st.camera.update(ui, st.game, steer);
    // Sculpting takes the mouse and keys of the picture.
    if crate::profile::engines::modulesystem::terrain::sculpt_panel::frame(ui, st.game, st.game_hovered) {
        st.gizmo.let_go();
        st.pressed = None;
        return;
    }
    handles(ui, st);
    click_select(ui, st, &project);
}

/// The menus' shortcuts, by the host's key for them (either key works on both).
#[cfg(target_vendor = "apple")]
const SHORTCUTS: (&str, &str, &str) = ("Cmd+S", "Cmd+Z", "Shift+Cmd+Z");
#[cfg(not(target_vendor = "apple"))]
const SHORTCUTS: (&str, &str, &str) = ("Ctrl+S", "Ctrl+Z", "Ctrl+Shift+Z");

/// The mods to choose from and a name for a new one. The one chosen.
fn choose_mod(ui: &Ui, st: &mut State) -> Option<String> {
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
fn set_mod(st: &mut State, name: String) {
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
fn ask_mod(ui: &Ui, st: &mut State) {
    if !st.ask_mod {
        return;
    }
    const TITLE: &str = "Which mod are you making?";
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
fn mod_menu(ui: &Ui, st: &mut State) {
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

fn menus(ui: &Ui, st: &mut State) {
    let (save, undo, redo) = SHORTCUTS;
    mod_menu(ui, st);
    let project = Project::current(&st.mod_name);
    ui.menu("File", || {
        if ui.menu_item_enabled_selected_with_shortcut("Save", save, false, st.unsaved() > 0) {
            st.save();
        }
        if super::new_stage::AT.get().is_some() {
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

const THICKNESS_STEP: f32 = 0.25;
const THICKNESS_RANGE: (f32, f32) = (0.25, 6.0);

fn thickness_file() -> Option<std::path::PathBuf> {
    Some(crate::config::support_dir()?.join("editor_line_thickness.txt"))
}

/// Sets the thickness of every debug line and outline (a factor on their width) and keeps it for the next run.
fn set_line_thickness(t: f32) {
    let t = t.clamp(THICKNESS_RANGE.0, THICKNESS_RANGE.1);
    crate::gpu::set_line_thickness(t);
    if let Some(f) = thickness_file() {
        let _ = std::fs::write(f, t.to_string());
    }
}

/// Ctrl+Alt+= and Ctrl+Alt+- change the thickness; the saved value is read on the first frame.
fn line_thickness_keys(ui: &Ui) {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| {
        if let Some(t) = thickness_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| t.trim().parse::<f32>().ok()) {
            crate::gpu::set_line_thickness(t.clamp(THICKNESS_RANGE.0, THICKNESS_RANGE.1));
        }
    });
    let io = ui.io();
    if !(io.key_ctrl() && io.key_alt()) || io.want_text_input() {
        return;
    }
    let t = crate::gpu::line_thickness();
    if ui.is_key_pressed(Key::Equal) {
        set_line_thickness(t + THICKNESS_STEP);
    } else if ui.is_key_pressed(Key::Minus) {
        set_line_thickness(t - THICKNESS_STEP);
    }
}

/// The camera and the primitive models, in View.
fn view(ui: &Ui, st: &mut State) {
    let mut t = crate::gpu::line_thickness();
    if ui.slider_f32("Line thickness (Ctrl+Alt +/-)", &mut t, THICKNESS_RANGE.0, THICKNESS_RANGE.1) {
        set_line_thickness(t);
    }
    if let Some(mut on) = super::with(|b| b.free_camera()).flatten() {
        if ui.menu_item_toggle_no_shortcut("Free camera", &mut on, true) {
            super::with(|b| b.set_free_camera(on));
        }
        ui.menu_item_toggle_no_shortcut("Fly the camera", &mut st.camera.fly, true);
        ui.menu_item_toggle_no_shortcut("Controller steers the camera", &mut st.camera.controller, true);
        ui.menu_item_toggle_no_shortcut("Load around the camera", &mut st.camera.load_around, true);
        if super::with(|b| b.frozen()).flatten().is_some() {
            ui.menu_item_toggle_no_shortcut("Freeze time", &mut st.camera.freeze, true);
        }
    }
    if let Some(mut on) = super::with(|b| b.primitives_shown()).flatten() {
        if ui.menu_item_toggle_no_shortcut("BancPrimitiveModel", &mut on, true) {
            super::with(|b| b.show_primitives(on));
        }
        ui.menu_item_toggle_no_shortcut("Rails", &mut st.show_rails, true);
    }
    if let Some(mut on) = super::with(|b| b.depths_lit()).flatten() {
        if ui.menu_item_toggle_no_shortcut("Light the Depths", &mut on, true) {
            super::with(|b| b.light_depths(on));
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

/// The rails of the map files the game has loaded, in the world (a file read earlier stays read after its scene is gone).
/// Where the version's rail manager is not known, those of every file read.
fn drawn_rails(doc: &Document) -> Vec<super::debug_draw::DrawnRail> {
    let selected = doc.selected_rail();
    let mut out = Vec::new();
    for (file, placed) in doc.rail_files() {
        let rails = doc.rails(&file).unwrap_or_default();
        if !rails_loaded(rails) {
            continue;
        }
        for rail in rails {
            let pieces = crate::profile::engines::modulesystem::engine::banc::rails::curve(rail).into_iter().map(|piece| piece.map(|p| transform::placed_at(&placed, p))).collect();
            let selected = selected.is_some_and(|s| s.file == file && Some(s.hash) == crate::profile::engines::modulesystem::engine::banc::rails::hash(rail));
            let handle = if selected { doc.selected_handle() } else { None };
            let points = if selected {
                Vec::new()
            } else {
                crate::profile::engines::modulesystem::engine::banc::rails::points(rail).iter().filter_map(crate::profile::engines::modulesystem::engine::banc::rails::position).map(|p| transform::placed_at(&placed, p)).collect()
            };
            out.push(super::debug_draw::DrawnRail { pieces, selected, points, handle });
        }
    }
    out
}

/// Whether a map file's rails are ones the game has loaded.
fn rails_loaded(rails: &[crate::profile::libs::byaml::byml::Byml]) -> bool {
    match crate::profile::engines::modulesystem::engine::banc::rail_mgr::RailMgr::instance() {
        Some(mgr) => rails.iter().filter_map(crate::profile::engines::modulesystem::engine::banc::rails::hash).any(|h| mgr.has(h)),
        None => true,
    }
}

/// How much is unsaved, and what was done last, at the end of the menu bar.
fn status(ui: &Ui, st: &mut State) {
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

/// The camera's controls, centred under the Game window's picture, on one line: smaller wherever it would not fit, and not
/// at all where it would be less than a pixel tall.
fn camera_hint(ui: &Ui, [x, y, w, h]: [f32; 4], hint: &str) {
    const MARGIN: f32 = 12.0;
    let room = (w - 2.0 * MARGIN).max(1.0);
    let [line, height] = ui.calc_text_size(hint);
    let scale = (room / line).min(1.0);
    let at = [x + (w - line * scale) * 0.5, y + h - MARGIN - height * scale];
    let size = ui.current_font_size() * scale;
    // Below a pixel nothing can be read (and Dear ImGui takes no font of size 0).
    if size >= 1.0 {
        ui.get_foreground_draw_list().add_text_with_font(ui.current_font(), size, at, [1.0, 1.0, 1.0, 0.8], hint, 0.0, None);
    }
}

/// The handles' colours: Blender 4.4's default theme (axis_x / y / z, gizmo_view_align).
const AXIS_COLORS: [[f32; 3]; 3] = [[1.0, 0.2, 0.3216], [0.5451, 0.8627, 0.0], [0.1569, 0.5647, 1.0]];
const VIEW_COLOR: [f32; 3] = [1.0, 1.0, 1.0];
/// Opacity of a handle idle and under the mouse (or dragged), Blender's.
const ALPHA: [f32; 2] = [0.6, 1.0];
/// Line widths (points), Blender's: axis lines and circles, plane outlines, rings.
const LINE: f32 = 2.0;
const PLANE_LINE: f32 = 1.0;
const RING_LINE: f32 = 3.0;
/// The turn's wedge colour, and a dragged arrow's copy where the drag began, Blender's.
const WEDGE: [f32; 4] = [0.8, 0.8, 0.8, 0.2];
const GHOST: [f32; 4] = [0.5, 0.5, 0.5, 0.5];
/// The help line's dash period (points), Blender's.
const HELP_DASH: f32 = 8.0;

fn handle_color(part: Part, held: bool) -> [f32; 4] {
    let c = match part {
        Part::Axis(k) | Part::Plane(k) => AXIS_COLORS[k],
        Part::View | Part::Ball => VIEW_COLOR,
    };
    [c[0], c[1], c[2], ALPHA[held as usize]]
}

/// What the handles move.
#[derive(Clone, Copy, PartialEq)]
enum Handled {
    Entry,
    /// An actor the game spawned at run time.
    Runtime,
    /// The selected point of a rail.
    Point,
}

/// Puts the selected object at `to`: a map entry or a rail's point through the document (undoable, saved), a runtime actor
/// live only.
fn place(st: &mut State, hash: u64, what: Handled, to: transform::Transform) {
    match what {
        Handled::Runtime => {
            super::with(|b| b.place_runtime(hash, to));
        }
        Handled::Entry => st.document.set(hash, to, true),
        Handled::Point => st.document.move_point(to.position, true),
    }
}

/// The selected object's handles: 1 moves it, 2 turns it, 3 sizes it (with Shift, every way alike); G / R / S do the same
/// from the keyboard; Shift+D copies it.
fn handles(ui: &Ui, st: &mut State) {
    let view = super::with(|b| b.view()).flatten();
    // A rail's point, a map entry, or an actor the game spawned at run time that was made from a placement (moved live, not
    // kept).
    let point = st.document.selected_point().map(|p| (0, transform::Transform { position: p, rotation: [0.0; 3], scale: [1.0; 3] }, Handled::Point));
    let selected = point.or_else(|| st.document.selected().filter(|(_, i)| i.exists_now).map(|(hash, i)| (hash, i.now, Handled::Entry))).or_else(|| {
        let actor = st.document.runtime()?;
        // Not one the game places anew every frame (worn, carried): handles there would move nothing.
        super::with(|b| b.runtime_placed(actor)).flatten().filter(|p| !p.set_by_game).map(|p| (actor, p.world, Handled::Runtime))
    });
    let (Some(view), Some((hash, mut now, handled))) = (view, selected) else { return st.gizmo.let_go() };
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
    st.gizmo.pixels_per_point = io.display_framebuffer_scale()[0];
    // Snapping while Ctrl is held (Shift too: finer), as Blender's.
    st.gizmo.snap = match (io.key_ctrl() || io.key_super(), io.key_shift()) {
        (false, _) => Snap::Off,
        (true, false) => Snap::On,
        (true, true) => Snap::Fine,
    };
    // (Not during a keyboard transform: there digits type its value.)
    if !io.want_text_input() && st.gizmo.modal.is_none() {
        for (key, mode) in [(Key::Key1, Mode::Move), (Key::Key2, Mode::Turn), (Key::Key3, Mode::Size)] {
            if ui.is_key_pressed(key) {
                st.gizmo.set_mode(mode);
            }
        }
    }
    // G / R: move, turn from the keyboard, as Blender's (sizing is the Size tool, 3: S flies the camera); X / Y / Z hold
    // it to an axis; a click or Enter keeps it, Esc or the right button puts the object back.
    st.modal_click = false;
    if !io.want_text_input() && st.game_hovered && st.gizmo.modal.is_none() && !ui.is_mouse_down(MouseButton::Right) {
        // Shift+D: a copy, moved from the keyboard right away, as Blender's (Esc leaves it where the original is).
        if io.key_shift() && ui.is_key_pressed(Key::D) {
            let copied = match handled {
                Handled::Entry => st.document.duplicate(hash).is_some(),
                Handled::Point => st.document.add_point(),
                Handled::Runtime => false,
            };
            if copied {
                st.gizmo.begin_modal(Mode::Move, &now, mouse);
            }
            return;
        }
        for (key, mode) in [(Key::G, Mode::Move), (Key::R, Mode::Turn)] {
            if ui.is_key_pressed(key) {
                st.gizmo.begin_modal(mode, &now, mouse);
            }
        }
    }
    if st.gizmo.modal.is_some() {
        for (key, k) in [(Key::X, 0), (Key::Y, 1), (Key::Z, 2)] {
            if !io.want_text_input() && ui.is_key_pressed(key) {
                st.gizmo.modal_axis(k, io.key_shift());
            }
        }
        // The middle button dragged toward an axis holds it, as Blender's.
        if ui.is_mouse_clicked(MouseButton::Middle) {
            st.pick_from = Some(mouse);
        }
        if !ui.is_mouse_down(MouseButton::Middle) {
            st.pick_from = None;
        }
        if let Some(from) = st.pick_from {
            st.gizmo.modal_pick(&view, size, from, mouse);
        }
        // A value typed in, as Blender's numeric input.
        if !io.want_text_input() {
            let digits = [Key::Key0, Key::Key1, Key::Key2, Key::Key3, Key::Key4, Key::Key5, Key::Key6, Key::Key7, Key::Key8, Key::Key9];
            let pads = [Key::Keypad0, Key::Keypad1, Key::Keypad2, Key::Keypad3, Key::Keypad4, Key::Keypad5, Key::Keypad6, Key::Keypad7, Key::Keypad8, Key::Keypad9];
            for (n, (d, p)) in digits.iter().zip(pads.iter()).enumerate() {
                if ui.is_key_pressed(*d) || ui.is_key_pressed(*p) {
                    st.gizmo.modal_type(char::from(b'0' + n as u8));
                }
            }
            for (key, c) in [(Key::Period, '.'), (Key::KeypadDecimal, '.'), (Key::Minus, '-'), (Key::KeypadSubtract, '-'), (Key::Backspace, '\u{8}')] {
                if ui.is_key_pressed(key) {
                    st.gizmo.modal_type(c);
                }
            }
        }
        if let Some(to) = st.gizmo.apply_modal(&view, size, mouse) {
            place(st, hash, handled, to);
            // Drawn where the object is going this frame, so the handles stay with the mouse.
            now = to;
        }
        if ui.is_key_pressed(Key::Escape) || ui.is_mouse_clicked(MouseButton::Right) {
            if let Some(from) = st.gizmo.end_modal() {
                place(st, hash, handled, from);
                now = from;
            }
            st.document.finish_drag();
            st.modal_click = true;
        } else if ui.is_mouse_clicked(MouseButton::Left) || ui.is_key_pressed(Key::Enter) {
            st.gizmo.end_modal();
            st.document.finish_drag();
            st.modal_click = true;
        }
    } else if ui.is_mouse_clicked(MouseButton::Left) && st.game_hovered && !io.key_alt() {
        st.gizmo.press(&view, size, &now, mouse);
    }
    if let Some(to) = st.gizmo.apply(&view, size, mouse, io.key_shift()).filter(|t| *t != now) {
        place(st, hash, handled, to);
        now = to;
    }
    let draw = ui.get_background_draw_list();
    let _inside = draw.push_clip_rect([st.game[0], st.game[1]], [st.game[0] + st.game[2], st.game[1] + st.game[3]], false);
    let over = st.game_hovered || st.gizmo.dragging();
    // Drawn as Blender 4.4 draws its transform gizmo (sizes in gizmo.rs, colours and widths above), each filled shape one
    // polygon (imgui smooths every filled shape's edge: shapes built of triangles show their seams).
    let poly = |points: &[[f32; 2]]| -> Vec<[f32; 2]> { points.iter().map(|&p| on_screen(p)).collect() };
    // Turning: while a ring is dragged, the angle turned so far.
    if let Some((wedge, k)) = st.gizmo.wedge(&view, size, mouse) {
        let w = poly(&wedge);
        // In pieces of at most a quarter turn, each convex.
        let quarter = super::gizmo::SIDES / 4;
        let mut i = 1;
        while i + 1 < w.len() {
            let end = (i + quarter).min(w.len() - 1);
            let piece: Vec<[f32; 2]> = std::iter::once(w[0]).chain(w[i..=end].iter().copied()).collect();
            draw.add_polyline(piece, WEDGE).filled(true).build();
            i = end;
        }
        // The lines from the middle to where the turn began (thin) and to where it is now.
        let c = handle_color(Part::Axis(k), true);
        if w.len() >= 2 {
            draw.add_line(w[0], w[1], c).thickness(1.0).build();
            draw.add_line(w[0], w[w.len() - 1], c).thickness(3.0).build();
        }
    }
    // A keyboard transform held to an axis: the axis across the view; turning or sizing: a dashed line from the middle to
    // the mouse (Blender's constraint line and help line).
    if let Some(([a, b], k)) = st.gizmo.modal_line(&view, size) {
        draw.add_line(on_screen(a), on_screen(b), handle_color(Part::Axis(k), true)).thickness(1.0).build();
    }
    // The value being typed, by the mouse (Blender shows it in the view's header).
    if let Some(m) = st.gizmo.modal.as_ref().filter(|m| !m.typed.is_empty()) {
        let axis = m.axis.map_or(String::new(), |k| format!("{}{} ", ["X", "Y", "Z"][k], if m.local { " (own)" } else { "" }));
        let unit = if m.mode == Mode::Turn { "\u{b0}" } else { "" };
        let at = on_screen([mouse[0] + 16.0, mouse[1] + 16.0]);
        draw.add_text(at, [1.0, 1.0, 1.0, 1.0], format!("{axis}{}{unit}", m.typed));
    }
    if let Some(c) = st.gizmo.modal_centre(&view, size) {
        // Blender's help line (transform_draw_cursors.cc): dashes of half an 8-point period, first in the background
        // colour at half opacity, then in the text colour over it a point up and left.
        let (c, m) = (on_screen(c), on_screen(mouse));
        let len = (m[0] - c[0]).hypot(m[1] - c[1]).max(1e-3);
        for (shift, color) in [(0.0, [0.0, 0.0, 0.0, 0.5]), (-1.0, [1.0, 1.0, 1.0, 1.0])] {
            let at = |d: f32| [c[0] + (m[0] - c[0]) * d / len + shift, c[1] + (m[1] - c[1]) * d / len + shift];
            let mut d = 0.0;
            while d < len {
                draw.add_line(at(d), at((d + HELP_DASH / 2.0).min(len)), color).thickness(1.0).build();
                d += HELP_DASH;
            }
        }
    }
    // A dragged arrow's grey copy where the drag began, as Blender's (its arrow gizmo's interaction draw).
    if let Some(g) = st.gizmo.ghost(&view, size) {
        let p = poly(&g.line);
        draw.add_line(p[0], p[1], GHOST).thickness(LINE).build();
        if g.head.len() >= 3 {
            draw.add_polyline(poly(&g.head), GHOST).filled(true).build();
        }
    }
    for h in st.gizmo.handles(&view, size, &now, mouse) {
        let held = h.held && over;
        if h.fade <= 0.0 {
            continue;
        }
        let mut color = handle_color(h.part, held);
        color[3] *= h.fade;
        let points = poly(&h.line);
        let ring = |points: &[[f32; 2]], width: f32, front: &[bool]| {
            for (i, l) in points.windows(2).enumerate() {
                // The far half shows while the ring is dragged, as Blender's.
                if st.gizmo.dragging() && held || front.get(i).copied().unwrap_or(true) {
                    draw.add_line(l[0], l[1], color).thickness(width).build();
                }
            }
        };
        match h.shape {
            Shape::Square => {
                draw.add_polyline(points.clone(), [color[0], color[1], color[2], color[3] * 0.5]).filled(true).build();
                let mut closed = points.clone();
                closed.push(points[0]);
                draw.add_polyline(closed, color).thickness(PLANE_LINE).build();
            }
            Shape::Ring => ring(&points, if matches!(h.part, Part::Axis(_)) { RING_LINE } else { LINE }, &h.front),
            Shape::Circle => ring(&points, LINE, &[]),
            // Blender draws its trackball only under the mouse, at a twentieth of a handle's opacity.
            Shape::Ball => {
                if held {
                    draw.add_polyline(points[..points.len() - 1].to_vec(), [color[0], color[1], color[2], color[3] * 0.05]).filled(true).build();
                }
            }
            Shape::Annulus => {
                ring(&points, LINE, &[]);
                let c = points.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / points.len() as f32, a[1] + p[1] / points.len() as f32]);
                let k = super::gizmo::ANNULUS_INNER;
                let inner: Vec<[f32; 2]> = points.iter().map(|p| [c[0] + (p[0] - c[0]) * k, c[1] + (p[1] - c[1]) * k]).collect();
                ring(&inner, LINE, &[]);
            }
            Shape::Arrow | Shape::Cube => {
                draw.add_line(points[0], points[1], color).thickness(LINE).build();
                // The head in one flat colour, as Blender's.
                if h.head.len() >= 3 {
                    draw.add_polyline(poly(&h.head), color).filled(true).build();
                }
            }
        }
    }
}

/// The Files window; a map double-clicked there opens in the Outliner.
/// The actor types shown as primitive models (things without a model of their own), each with how many are spawned and
/// whether it is drawn; a search narrows the list.
fn visibility(ui: &Ui, st: &mut State) {
    if super::with(|b| b.primitives_shown()).flatten() != Some(true) {
        ui.text_disabled("BancPrimitiveModel is hidden (View).");
        return;
    }
    ui.set_next_item_width(-160.0);
    ui.input_text("##vis_filter", &mut st.vis_filter).hint("search types").build();
    let filter = st.vis_filter.to_lowercase();
    let types: Vec<(String, usize, bool)> =
        super::debug_draw::types().into_iter().filter(|t| filter.is_empty() || t.0.to_lowercase().contains(&filter)).collect();
    ui.same_line();
    if ui.button("Show all") {
        types.iter().for_each(|t| super::debug_draw::set_hidden(&t.0, false));
    }
    ui.same_line();
    if ui.button("Hide all") {
        types.iter().for_each(|t| super::debug_draw::set_hidden(&t.0, true));
    }
    ui.separator();
    ui.child_window("##vis_list").build(ui, || {
        for (name, count, hidden) in &types {
            let mut shown = !hidden;
            if ui.checkbox(format!("{name}  ({count})##vis_{name}"), &mut shown) {
                super::debug_draw::set_hidden(name, !shown);
            }
        }
    });
}

/// The Collision window: the entities (what collides) and the sensors (volumes that only overlap), each by what its bodies
/// are for and by layer, with how many bodies there are.
fn collision(ui: &Ui) {
    use crate::profile::engines::modulesystem::engine::physics::physics_draw::{self, Kind};
    if !physics_draw::shown() {
        ui.text_disabled("Collision is hidden (View > Draw collision).");
        return;
    }
    let mut picking = physics_draw::picking();
    if ui.checkbox("Click picks collision##col_pick", &mut picking) {
        physics_draw::set_picking(picking);
    }
    if let Some(hit) = physics_draw::last_hit() {
        let owner = hit.owner.and_then(|o| crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor(o).type_name());
        let kind = hit.kind.map_or(String::new(), |k| format!("{}, ", kind_label(k).0));
        let layer = hit.sub_layer.map_or(hit.layer.clone(), |s| format!("{} / {s}", hit.layer));
        let of = match (owner, hit.actor) {
            (Some(n), _) => format!("entry {n}"),
            (None, Some((_, n))) => format!("{n} (made while playing)"),
            (None, None) => "no known owner".to_string(),
        };
        let rest = if hit.at_rest { ", at rest" } else { "" };
        ui.text_wrapped(format!("{kind}{layer} at {:.1} m{rest}, {of}", hit.distance));
    }
    use physics_draw::HitsOf;
    let layers = [physics_draw::layers(0), physics_draw::layers(1)];
    let name = |of: Option<HitsOf>| match of {
        None => "Everything".to_string(),
        Some(HitsOf::Picked) => "What the clicked body hits".to_string(),
        Some(HitsOf::Layer(w, l)) => {
            let layer = layers[w].get(l as usize).map_or("", |l| l.0.as_str());
            format!("What {layer} hits{}", if w == 0 { "" } else { " (sensor)" })
        }
    };
    let now = physics_draw::hits_of();
    if let Some(_open) = ui.begin_combo("Show##col_hits", name(now)) {
        let picked = physics_draw::last_hit().map(|_| HitsOf::Picked);
        let of_layers = (0..layers.len()).flat_map(|w| (0..layers[w].len() as u32).map(move |l| HitsOf::Layer(w, l)));
        for (i, of) in std::iter::once(None).chain(picked.map(Some)).chain(of_layers.map(Some)).enumerate() {
            if ui.selectable_config(format!("{}##col_hits{i}", name(of))).selected(of == now).build() {
                physics_draw::set_hits_of(of);
            }
        }
    }
    if ui.is_item_hovered() {
        ui.tooltip_text("Only the bodies the game's collision filter lets it hit.");
    }
    ui.separator();
    ui.child_window("##col_kinds").build(ui, || {
        for (world, name, about) in [
            (0, "Entities", "What collides and is simulated (world 0)"),
            (1, "Sensors", "Volumes that overlap others and never push (world 1)"),
        ] {
            let mut on = physics_draw::world_shown(world);
            if ui.checkbox(format!("{name}##col_world{world}"), &mut on) {
                physics_draw::show_world(world, on);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(about);
            }
            let _off = ui.begin_disabled_with_cond(!on);
            ui.indent();
            for kind in Kind::ALL.into_iter().filter(|k| k.world() == world) {
                let (label, about) = kind_label(kind);
                swatches(ui, &physics_draw::kind_colors(kind));
                let mut shown = physics_draw::kind_shown(kind);
                if ui.checkbox(format!("{label}  ({})##col_kind{}", physics_draw::kind_count(kind), kind as u32), &mut shown) {
                    physics_draw::show_kind(kind, shown);
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text(about);
                }
            }
            let layers = physics_draw::layers(world);
            if let Some(_open) = ui.tree_node(format!("Layers ({})##col_layers{world}", layers.len())) {
                for (i, (layer, color, count, hidden)) in layers.into_iter().enumerate() {
                    // Black is no colour: the body's kind gives it.
                    if color[..3] == [0.0; 3] {
                        let h = ui.text_line_height();
                        ui.dummy([h * 0.8, h]);
                        ui.same_line();
                    } else {
                        swatch(ui, color);
                    }
                    let mut shown = !hidden;
                    if ui.checkbox(format!("{layer}  ({count})##col_{world}_{i}"), &mut shown) {
                        physics_draw::set_layer_hidden(world, i as u32, !shown);
                    }
                }
            }
            ui.unindent();
        }
    });
}

/// A kind of collision body's name, and what it is and how it is drawn.
fn kind_label(kind: crate::profile::engines::modulesystem::engine::physics::physics_draw::Kind) -> (&'static str, &'static str) {
    use crate::profile::engines::modulesystem::engine::physics::physics_draw::Kind;
    match kind {
        Kind::Scenery => ("Static scenery", "The map sections' collision, baked into compounds (solid)"),
        Kind::Static => ("Static bodies", "Objects' own bodies that stay in place (solid)"),
        Kind::Dynamic => ("Dynamic bodies", "Moved by the simulation (solid)"),
        Kind::Keyframed => ("Kinematic bodies", "Moved by the game, pushing what they meet (dashed)"),
        Kind::Character => ("Characters", "Bodies in the character layers (solid)"),
        Kind::Helper => ("Air walls", "Invisible walls (dotted)"),
        Kind::Target => ("Targets", "What attacks can hit (dotted)"),
        Kind::Attack => ("Attacks", "What hits targets (dotted)"),
        Kind::Area => ("Areas", "Zones: indoors, water, gloom and others (outlines)"),
        Kind::Chemical => ("Chemistry", "Fire, water, electricity and what they affect (dotted)"),
        Kind::Perception => ("Perception", "What sees and hears, and what can be noticed (dotted)"),
        Kind::Sensor => ("Other sensors", "Sensors in any other layer (dotted)"),
    }
}

/// A square of a colour at the start of a line.
pub(crate) fn swatch(ui: &Ui, color: [f32; 4]) {
    swatches(ui, &[color]);
}

/// A square at the start of a line, divided among `colors` from left to right.
fn swatches(ui: &Ui, colors: &[[f32; 4]]) {
    let (at, h) = (ui.cursor_screen_pos(), ui.text_line_height());
    let width = h * 0.6 / colors.len().max(1) as f32;
    let list = ui.get_window_draw_list();
    for (i, &color) in colors.iter().enumerate() {
        let x = at[0] + width * i as f32;
        list.add_rect([x, at[1] + h * 0.2], [x + width, at[1] + h * 0.8], color).filled(true).build();
    }
    ui.dummy([h * 0.8, h]);
    ui.same_line();
}

/// The Navmesh window: the kind of character the mesh is seen as, the sections loaded, and each material (in the colour it
/// is drawn in, with how many of the drawn faces are in it and what it is to that character).
fn navmesh(ui: &Ui) {
    use crate::profile::engines::modulesystem::engine::physics::navmesh_draw;
    if !navmesh_draw::shown() {
        ui.text_disabled("The nav mesh is hidden (View).");
        return;
    }
    let (sections, materials) = navmesh_draw::stats();
    ui.text(format!("Sections loaded: {sections}"));
    if let Some(counts) = navmesh_draw::sources() {
        use navmesh_draw::Source;
        for (source, n) in Source::ALL.into_iter().zip(counts) {
            let (label, about) = match source {
                Source::Tile => ("Field tiles", "The field's own nav mesh, the tiles loaded now"),
                Source::Stage => ("Stage mesh", "The stage's one nav mesh"),
                Source::Object => ("Objects' meshes", "Made while playing, for single objects"),
            };
            let mut on = navmesh_draw::source_shown(source);
            if ui.checkbox(format!("{label}  ({n})##nav_source{}", source as u32), &mut on) {
                navmesh_draw::show_source(source, on);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(about);
            }
        }
    }
    let characters = navmesh_draw::characters();
    if !characters.is_empty() {
        let view = navmesh_draw::view_as();
        let name = |v: Option<usize>| v.and_then(|i| characters.get(i)).map_or("Material", |n| n.as_str());
        if let Some(_open) = ui.begin_combo("View as", name(view)) {
            for to in std::iter::once(None).chain((0..characters.len()).map(Some)) {
                if ui.selectable_config(name(to)).selected(to == view).build() {
                    navmesh_draw::set_view_as(to);
                }
            }
        }
        if ui.is_item_hovered() {
            ui.tooltip_text("By material, or by where a kind of character can go: the costs its paths are found with.");
        }
    }
    ui.separator();
    ui.child_window("##nav_materials").build(ui, || {
        use crate::profile::libs::phive::config::Passage;
        for (name, color, count, passage) in materials {
            swatch(ui, color);
            let passage = match passage {
                None => String::new(),
                Some(Passage::Cost(c)) => format!("  cost x{c}"),
                Some(Passage::LeaveOnly) => "  only left, not entered".to_string(),
                Some(Passage::Closed) => "  closed".to_string(),
            };
            ui.text(format!("{name}  ({count}){passage}"));
        }
    });
}

fn assets(ui: &Ui, st: &mut State) {
    use super::assets_panel::Ask;
    match st.assets.draw(ui) {
        Some(Ask::OpenMap(path)) => {
            st.path = path;
            st.load();
            st.show_map_file = true;
            crate::host::workspace::show("ed_world");
        }
        Some(Ask::OpenActor(name)) => {
            st.params.open(&name);
            crate::host::workspace::show("ed_actor");
        }
        Some(Ask::Open(key, form)) => open_document(st, key, form),
        None => {}
    }
}

fn open_document(st: &mut State, key: super::documents::Key, form: Option<super::documents::Form>) {
    st.documents.open(key, form, &st.out, Project::current(&st.mod_name));
    crate::host::workspace::show("ed_asset_view");
}

/// The Documents window: the files open, each in a tab.
fn documents(ui: &Ui, st: &mut State) {
    if let Some(key) = st.documents_panel.draw(ui, &mut st.documents) {
        open_document(st, key, None);
    }
}

/// How far the mouse may move in a click (pixels).
const CLICK: f32 = 4.0;

/// A click in the game's picture selects what is there; where there is nothing, nothing any more. What is there is
/// looked for from the press on, so it is known by the time the button is let go.
/// Origin dots of the shown primitive models (actors without a model of their own), as Blender draws object origins
/// (its theme's "Object Origin Size", 6 points): drawn over the Game window; the one under `mouse` (its dot, or a box's
/// edge within the drawn line's width), if any.
fn origin_under(ui: &Ui, st: &State, mouse: [f32; 2]) -> Option<u64> {
    const ORIGIN_SIZE: f32 = 6.0;
    // The wireframe's colour (debug_draw), faint.
    const AREA_FACE: [f32; 4] = [0.7, 0.7, 0.7, 0.04];
    let origins = super::debug_draw::origins();
    if origins.is_empty() || !crate::host::workspace::is_active() {
        return None;
    }
    let near_edge = |a: [f32; 2], b: [f32; 2]| {
        let (d, m) = ([b[0] - a[0], b[1] - a[1]], [mouse[0] - a[0], mouse[1] - a[1]]);
        let t = ((m[0] * d[0] + m[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-6)).clamp(0.0, 1.0);
        (m[0] - t * d[0]).hypot(m[1] - t * d[1]) <= super::debug_draw::LINE_WIDTH
    };
    let view = super::with(|b| b.view()).flatten()?;
    let [gx, gy, gw, gh] = st.game;
    if gw <= 0.0 || gh <= 0.0 {
        return None;
    }
    let draw = ui.get_background_draw_list();
    let _inside = draw.push_clip_rect([st.game[0], st.game[1]], [st.game[0] + st.game[2], st.game[1] + st.game[3]], false);
    let r = ORIGIN_SIZE / 2.0;
    let mut under = None;
    for shown in origins.iter() {
        let (pre_actor, at) = (shown.pre_actor, shown.origin);
        // Faint faces, so a volume reads as one (each face whole on screen or not at all).
        for face in &shown.faces {
            let pts: Option<Vec<[f32; 2]>> = face.iter().map(|w| view.project(*w, [gw, gh]).map(|p| [p[0] + gx, p[1] + gy])).collect();
            if let Some(pts) = pts {
                draw.add_polyline(pts, AREA_FACE).filled(true).build();
            }
        }
        if under.is_none() {
            let on = |w: [f32; 3]| view.project(w, [gw, gh]).map(|p| [p[0] + gx, p[1] + gy]);
            if shown.edges.iter().any(|[a, b]| on(*a).zip(on(*b)).is_some_and(|(a, b)| near_edge(a, b))) {
                under = Some(pre_actor);
            }
        }
        let Some(p) = view.project(at, [gw, gh]) else { continue };
        let c = [p[0] + gx, p[1] + gy];
        if c[0] < gx || c[1] < gy || c[0] > gx + gw || c[1] > gy + gh {
            continue;
        }
        draw.add_circle(c, r, [1.0, 1.0, 1.0, 0.9]).filled(true).build();
        draw.add_circle(c, r, [0.0, 0.0, 0.0, 0.9]).thickness(1.0).build();
        if (mouse[0] - c[0]).hypot(mouse[1] - c[1]) <= r {
            under = Some(pre_actor);
        }
    }
    under
}

/// Dots on the selected rail's points, in its colour, its selected point larger, and the ends of that point's handle (the
/// other rails' points are drawn in the scene: debug_draw). The point or handle end under `mouse`, if any: (map file, rail,
/// point, handle end).
fn point_under(ui: &Ui, st: &State, mouse: [f32; 2]) -> Option<(String, u64, usize, Option<super::document::HandleEnd>)> {
    const POINT_SIZE: f32 = super::debug_draw::POINT_SIZE;
    const SELECTED: [f32; 4] = [1.0, 0.75, 0.1, 1.0];
    // debug_draw's handle colour.
    const HANDLE: [f32; 4] = [0.3, 0.8, 1.0, 1.0];
    if !st.show_rails || !crate::host::workspace::is_active() {
        return None;
    }
    let view = super::with(|b| b.view()).flatten()?;
    let [gx, gy, gw, gh] = st.game;
    if gw <= 0.0 || gh <= 0.0 {
        return None;
    }
    let draw = ui.get_background_draw_list();
    let _inside = draw.push_clip_rect([st.game[0], st.game[1]], [st.game[0] + st.game[2], st.game[1] + st.game[3]], false);
    let selected = st.document.selected_rail();
    let mut under = None;
    for (file, placed) in st.document.rail_files() {
        let rails = st.document.rails(&file).unwrap_or_default();
        if !rails_loaded(rails) {
            continue;
        }
        for rail in rails {
            let Some(hash) = crate::profile::engines::modulesystem::engine::banc::rails::hash(rail) else { continue };
            let ours = selected.filter(|s| s.file == file && s.hash == hash);
            for (i, p) in crate::profile::engines::modulesystem::engine::banc::rails::points(rail).iter().enumerate() {
                let Some(at) = crate::profile::engines::modulesystem::engine::banc::rails::position(p).and_then(|p| view.project(transform::placed_at(&placed, p), [gw, gh])) else { continue };
                let c = [at[0] + gx, at[1] + gy];
                if c[0] < gx || c[1] < gy || c[0] > gx + gw || c[1] > gy + gh {
                    continue;
                }
                let r = if ours.is_some_and(|s| s.point == Some(i)) { POINT_SIZE } else { POINT_SIZE / 2.0 };
                if ours.is_some() {
                    draw.add_circle(c, r, SELECTED).filled(true).build();
                    draw.add_circle(c, r, [0.0, 0.0, 0.0, 0.9]).thickness(1.0).build();
                }
                if under.is_none() && (mouse[0] - c[0]).hypot(mouse[1] - c[1]) <= r.max(POINT_SIZE / 2.0) {
                    under = Some((file.clone(), hash, i, None));
                }
            }
        }
    }
    // The selected point's handle ends take the click before the points.
    if let (Some(s), Some([_, back, out])) = (selected, st.document.selected_handle()) {
        use super::document::HandleEnd;
        for (end, at) in [(HandleEnd::Out, out), (HandleEnd::Back, back)] {
            let Some(at) = view.project(at, [gw, gh]) else { continue };
            let c = [at[0] + gx, at[1] + gy];
            let chosen = st.document.rail_handle() == Some(end);
            let r = if chosen { POINT_SIZE } else { POINT_SIZE * 0.75 };
            draw.add_circle(c, r, HANDLE).filled(true).build();
            draw.add_circle(c, r, [0.0, 0.0, 0.0, 0.9]).thickness(1.0).build();
            if (mouse[0] - c[0]).hypot(mouse[1] - c[1]) <= r {
                under = Some((s.file.clone(), s.hash, s.point.unwrap_or(0), Some(end)));
            }
        }
    }
    under
}

fn click_select(ui: &Ui, st: &mut State, project: &Project) {
    // A click on collision, answered: the map entry it is of is selected, or the live actor that has none.
    if let Some(hit) = crate::profile::engines::modulesystem::engine::physics::physics_draw::take_hit() {
        let found = hit.and_then(|h| h.owner.map(objects::Picked::Entry).or(h.actor.map(|a| objects::Picked::Runtime(a.0))));
        st.press_pick = Some((Some(found), true));
    }
    if let Some(found) = super::with(|b| b.picked()).flatten() {
        if let Some(p) = st.press_pick.as_mut() {
            p.0 = Some(found);
        }
    }
    let io = ui.io();
    let at = io.mouse_pos();
    let origin = origin_under(ui, st, at);
    let point = point_under(ui, st, at);
    if ui.is_mouse_clicked(MouseButton::Left) {
        // With Option held a drag moves a camera; the click that keeps a keyboard transform selects nothing.
        st.pressed = (st.game_hovered && !io.key_alt() && !st.gizmo.dragging() && !st.modal_click).then_some(at);
        let [x, y, w, h] = st.game;
        st.press_point = None;
        if st.pressed.is_some() && point.is_some() {
            // A rail's point takes the click, as an origin dot does: the selected rail's at once, another's where it is seen.
            let selected = point.as_ref().is_some_and(|p| st.document.selected_rail().is_some_and(|s| s.file == p.0 && s.hash == p.1));
            st.press_point = point;
            st.press_pick = None;
            if !selected && w > 0.0 && h > 0.0 {
                super::with(|b| b.pick([(at[0] - x) / w * 2.0 - 1.0, 1.0 - (at[1] - y) / h * 2.0]));
                st.press_pick = Some((None, false));
            }
        } else if st.pressed.is_some() && origin.is_some() {
            // An origin dot (a model-less actor's) takes the click, as Blender's origins do.
            st.press_pick = Some((Some(origin.map(objects::Picked::Entry)), false));
        } else if st.pressed.is_some() && w > 0.0 && h > 0.0 && crate::profile::engines::modulesystem::engine::physics::physics_draw::picking() && crate::profile::engines::modulesystem::engine::physics::physics_draw::shown() {
            // The ray through the pixel, against the collision drawn.
            if let Some(view) = super::with(|b| b.view()).flatten() {
                crate::profile::engines::modulesystem::engine::physics::physics_draw::pick(view.eye, view.ray([at[0] - x, at[1] - y], [w, h]));
            }
            st.press_pick = None;
        } else if st.pressed.is_some() && w > 0.0 && h > 0.0 {
            super::with(|b| b.pick([(at[0] - x) / w * 2.0 - 1.0, 1.0 - (at[1] - y) / h * 2.0]));
            st.press_pick = Some((None, false));
        }
    }
    if ui.is_mouse_released(MouseButton::Left) {
        let click = st.pressed.take().is_some_and(|p| (p[0] - at[0]).hypot(p[1] - at[1]) < CLICK);
        match st.press_pick.as_mut() {
            Some(p) if click => p.1 = true,
            _ => st.press_pick = None,
        }
        if !click {
            st.press_point = None;
        } else if st.press_pick.is_none() {
            select_point(st);
        }
    }
    let Some((Some(found), true)) = st.press_pick else { return };
    st.press_pick = None;
    if let Some((file, rail, i, _)) = &st.press_point {
        if super::with(|b| b.view()).flatten().is_some_and(|v| point_seen(&st.document, &v, st.game[3], file, *rail, *i)) {
            return select_point(st);
        }
        st.press_point = None;
    }
    match found {
        Some(objects::Picked::Runtime(actor)) => {
            st.document.select_runtime(actor);
            st.insp_sel = None;
            show_details(st, Details::Selection);
        }
        Some(objects::Picked::Entry(id)) => {
            let live = objects::live_objects();
            let label = live.iter().find(|o| o.id == id).and_then(|o| o.path.last()).map_or("", |f| f.name.as_str());
            st.document.select(id, label, project);
            st.insp_sel = Some(id);
            show_details(st, Details::Selection);
        }
        None => {
            st.document.deselect();
            st.details = Details::Selection;
            st.insp_sel = None;
        }
    }
}

/// Selects the rail point pressed.
fn select_point(st: &mut State) {
    let Some((file, rail, i, end)) = st.press_point.take() else { return };
    st.document.select_rail(&file, rail, Some(i));
    st.document.set_rail_handle(end);
    st.insp_sel = None;
    show_details(st, Details::Selection);
}

/// Whether point `i` of a rail is seen where it was clicked, in a picture `height` high: nothing drawn there is in front of
/// it, give or take the size it is drawn with (it may be halfway in the ground it is on).
fn point_seen(doc: &Document, view: &objects::View, height: f32, file: &str, rail: u64, i: usize) -> bool {
    let Some((_, placed)) = doc.rail_files().into_iter().find(|f| f.0 == file) else { return false };
    let rails = doc.rails(file).unwrap_or_default();
    let Some(rail) = rails.iter().find(|r| crate::profile::engines::modulesystem::engine::banc::rails::hash(r) == Some(rail)) else { return false };
    let Some(at) = crate::profile::engines::modulesystem::engine::banc::rails::points(rail).get(i).and_then(crate::profile::engines::modulesystem::engine::banc::rails::position) else { return false };
    let ahead = view.distance_ahead(transform::placed_at(&placed, at));
    let size = super::debug_draw::POINT_SIZE * 2.0 * view.up * ahead / height.max(1.0);
    super::picking::seen_at_pick(ahead - size)
}

/// How the free camera is moved, whether the game loads the world around it, and whether the world stands still meanwhile.
struct Camera {
    fly: bool,
    /// The controller steers it, not the game.
    controller: bool,
    load_around: bool,
    freeze: bool,
    /// It was on at the last frame.
    on: bool,
    /// How many times as fast it flies.
    speed: f32,
}

impl Camera {
    const NEW: Camera = Camera { fly: true, controller: true, load_around: true, freeze: true, on: false, speed: 1.0 };

    /// Moves the free camera while it is on.
    fn update(&mut self, ui: &Ui, game: [f32; 4], hovered: bool) {
        let on = super::with(|b| b.free_camera()).flatten() == Some(true) || crate::profile::debug_camera() == Some(true);
        if on {
            // While it steers, the mouse stays where it is.
            let (a, b) = (crate::host::workspace::take_steered(), ui.io().mouse_delta());
            let by = [a[0] + b[0], a[1] + b[1]];
            let hint = if self.fly { self.flown(ui, by, hovered) } else { self.dragged(ui, by, hovered) };
            camera_hint(ui, game, hint);
            super::with(|b| b.load_around_camera(self.load_around));
            super::with(|b| b.freeze(self.freeze));
        } else if self.on {
            super::with(|b| b.fly_camera(None));
            super::with(|b| b.load_around_camera(false));
            super::with(|b| b.freeze(false));
        }
        crate::host::workspace::set_steers(on && hovered);
        crate::host::input::take_controller(on && self.controller);
        self.on = on;
    }

    /// What the controller does to it, as the game's own camera control takes one: the left stick turns it, the right one
    /// moves it, A and B raise and sink it, X and Y bring it nearer and farther (flying: slower, faster).
    fn steered(&self) -> objects::Flight {
        let mut flight = objects::Flight { orbit: !self.fly, speed: 1.0, ..Default::default() };
        if self.controller {
            let (buttons, [lx, ly, rx, ry]) = crate::host::input::controller_state();
            let axis = |plus: u32, minus: u32| (buttons >> plus & 1) as f32 - (buttons >> minus & 1) as f32;
            // NpadButton: A 0, B 1, X 2, Y 3.
            (flight.turn, flight.go, flight.rise, flight.away) = ([lx, ly], [rx, ry], axis(0, 1), axis(3, 2));
        }
        flight
    }

    /// W A S D and Q E move it (Shift: faster) while the pointer is on the picture, the right button turns it, and the
    /// wheel changes how fast.
    fn flown(&mut self, ui: &Ui, dragged: [f32; 2], hovered: bool) -> &'static str {
        // The right button pressed on the picture takes the keyboard from any text field, so the keys fly at once.
        if hovered && ui.is_mouse_clicked(MouseButton::Right) {
            ui.set_window_focus(None);
        }
        let io = ui.io();
        let held = ui.is_mouse_down(MouseButton::Right);
        let mut flight = self.steered();
        if !io.want_text_input() && !io.key_ctrl() && !io.key_super() {
            let axis = |plus, minus| ui.is_key_down(plus) as i32 as f32 - ui.is_key_down(minus) as i32 as f32;
            flight.fast = io.key_shift();
            // W A S D / Q E over the picture (no editing key uses them; Shift+D copies), the arrows and Page Up / Down
            // at any time.
            if (held || hovered) && !(flight.fast && ui.is_key_down(Key::D) && !held) {
                flight.go = [flight.go[0] + axis(Key::D, Key::A), flight.go[1] + axis(Key::W, Key::S)];
                flight.rise += axis(Key::E, Key::Q);
            }
            if !ui.is_any_item_active() {
                let go = [axis(Key::RightArrow, Key::LeftArrow), axis(Key::UpArrow, Key::DownArrow)];
                let rise = axis(Key::PageUp, Key::PageDown);
                flight.go = [flight.go[0] + go[0], flight.go[1] + go[1]];
                flight.rise += rise;
            }
        }
        flight.go = flight.go.map(|v| v.clamp(-1.0, 1.0));
        flight.rise = flight.rise.clamp(-1.0, 1.0);
        if hovered {
            if held {
                let [x, y] = dragged;
                flight.turn = [flight.turn[0] + x * TURN, flight.turn[1] - y * TURN];
            }
            let wheel = io.mouse_wheel();
            let [slowest, fastest] = SPEEDS;
            self.speed = (self.speed * FASTER.powf(wheel)).clamp(slowest, fastest);
        }
        flight.speed = self.speed;
        super::with(|b| b.fly_camera(Some(flight)));
        "Free camera: W A S D fly, Q E down and up (Shift faster), or the arrows and Page Up / Down; hold the right button to look around; scroll sets the speed; controller: left stick looks, right stick moves, A B up and down, Y X faster and slower; G R move, turn the selected (X Y Z for an axis), 3 sizes"
    }

    /// The right button turns it about what it looks at; the middle one, or Shift with the right one or the wheel (for
    /// trackpads), pans; the wheel goes nearer or farther. With Option held, the drags agl's debug camera takes: left
    /// rotates, middle pans, and right, or left and middle together, go nearer or farther.
    fn dragged(&mut self, ui: &Ui, [x, y]: [f32; 2], hovered: bool) -> &'static str {
        super::with(|b| b.fly_camera(Some(self.steered())));
        let io = ui.io();
        if hovered {
            use objects::CameraDrag::{Dolly, Pan, Rotate};
            let drag = |what, by| super::with(|b| b.drag_camera(what, by));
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

/// The Outliner: what is in the world, or the entries of any map file, loaded or not.
fn outliner(ui: &Ui, st: &mut State) {
    let Some(_bar) = ui.tab_bar("outliner") else { return };
    if let Some(_tab) = ui.tab_item("World") {
        inspector_panel(ui, st);
    }
    let show = if std::mem::take(&mut st.show_map_file) { TabItemFlags::SET_SELECTED } else { TabItemFlags::NONE };
    if let Some(_tab) = ui.tab_item_with_flags("Banc", None, show) {
        map_file(ui, st);
    }
}

fn map_file(ui: &Ui, st: &mut State) {
    ui.input_text("Banc", &mut st.path).build();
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
            st.details = Details::Entry;
            crate::host::workspace::open("ed_selected");
        }
    }
}

fn properties(ui: &Ui, st: &mut State) {
    let Some(sel) = st.selected else {
        ui.text_disabled("Select an entry in the Outliner's Banc tab.");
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
        if let Some(h) = actor.get("Hash").and_then(Byml::as_u64) {
            ui.text_disabled(format!("Hash {h:#018x}"));
        }
        if let Some(h) = actor.get("SRTHash").and_then(Byml::as_u64) {
            ui.same_line();
            ui.text_disabled(format!("SRTHash {h:#010x}"));
        }
    }
    // Per-instance parameters (Dynamic), each editable by its type, dictionaries and lists as branches.
    let params = st.dynamic_params(sel);
    if !params.is_empty() {
        ui.separator();
        ui.text_disabled(format!("Dynamic ({})", params.len()));
        for (key, val) in &params {
            if let Some(new) = field_widget(ui, key, val) {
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
    if super::with(|b| b.free_camera()).flatten().is_some() && super::with(|b| b.frozen()).flatten().is_some() {
        ui.checkbox("Freeze time", &mut st.camera.freeze);
        ui.same_line();
    }
    if super::with(|b| b.can_reset()) == Some(true) {
        if ui.small_button("Reset to placement") {
            super::with(|b| b.reset_to_placement());
        }
        if ui.is_item_hovered() {
            ui.tooltip_text("Every placed object back where its map puts it (the game's own reset)");
        }
        ui.same_line();
    }
    if let Some(mut on) = super::with(|b| b.primitives_shown()).flatten() {
        if ui.checkbox("Show areas", &mut on) {
            super::with(|b| b.show_primitives(on));
        }
    }
}

/// The Changes window: what the mod changes.
fn changes(ui: &Ui, st: &mut State) {
    let project = Project::current(&st.mod_name);
    let mut files: Vec<String> = st.out.paths().map(|p| p.strip_prefix("romfs/").unwrap_or(p).to_string()).collect();
    files.extend(taken_out(&st.out).map(|p| format!("{p}  (the game's own again)")));
    files.extend(st.document.changed_rails().map(|f| format!("rails of {f}")));
    files.extend(st.documents.changes().into_iter().map(|c| match c.key.archive {
        Some(archive) => format!("{}  (in {archive})", c.key.path),
        None => c.key.path,
    }));
    files.extend(st.doc_changed.then(|| st.doc_path.clone()));
    let unsaved = changes_panel::Unsaved {
        terrain: crate::profile::engines::modulesystem::terrain::sculpt::unsaved(),
        parameters: st.params.changed().into_iter().map(|(pack, file, _)| (pack, file)).collect(),
        files,
    };
    match st.changes.draw(ui, &st.document, &project, &st.out, &unsaved) {
        None => {}
        Some(changes_panel::Ask::Select(hash)) => go_to(st, hash, &project),
        Some(changes_panel::Ask::Revert { hash, saved }) => match changes_panel::revert(&mut st.document, hash, &saved, &project) {
            Ok(()) => {}
            Err(Some(why)) => st.status = why,
            Err(None) => st.take_out(move |project, out, placed| {
                saved.iter().try_for_each(|c| {
                    let placed = placed(c.hash).or((!matches!(c.what, super::mod_changes::What::Moved | super::mod_changes::What::Added)).then_some(transform::IDENTITY));
                    let placed = placed.ok_or("go to where it is first: its map file is placed when it is loaded")?;
                    super::mod_changes::revert_entry(project, out, c, &placed)
                })
            }),
        },
        Some(changes_panel::Ask::RevertFile(file)) => st.take_out(move |project, out, _| super::mod_changes::revert_file(project, out, &file)),
    }
}

/// The Problems window.
fn problems(ui: &Ui, st: &mut State) {
    let project = Project::current(&st.mod_name);
    if let Some(changes_panel::Ask::Select(hash)) = st.changes.problems(ui, &project, &st.out) {
        go_to(st, hash, &project);
    }
}

/// Selects the map entry `hash` and shows it, where its map file is loaded.
fn go_to(st: &mut State, hash: u64, project: &Project) {
    match st.document.select_entry(hash, project) {
        Some(id) => {
            st.insp_sel = Some(id);
            st.details = Details::Selection;
            crate::host::workspace::show("ed_selected");
        }
        None => st.status = "It is not in the part of the world that is loaded now.".to_string(),
    }
}

/// The game's files that are to leave the mod.
fn taken_out(out: &ModBuilder) -> impl Iterator<Item = &str> {
    out.removed().filter_map(|p| p.strip_prefix("romfs/"))
}

fn inspector_panel(ui: &Ui, st: &mut State) {
    if !super::is_installed() {
        ui.text_disabled("This game has no editor yet.");
        return;
    }
    let live = objects::live_objects();
    if !Arc::ptr_eq(&live, &st.insp) {
        st.insp = live;
        let chosen = std::mem::take(&mut st.env_scenes);
        st.env_scenes = super::with(|b| b.env_sets())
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
        let label = format!("{label} environment");
        let style = ui.clone_style();
        let beside = ui.calc_text_size(&label)[0] + ui.calc_text_size("Apply")[0] + 2.0 * style.frame_padding()[0] + style.item_inner_spacing()[0] + style.item_spacing()[0];
        ui.set_next_item_width(-beside);
        ui.combo_simple_string(format!("{label}##env{scene}"), choice, &names);
        ui.same_line();
        if ui.button(format!("Apply##env{scene}")) {
            if let Some(&(index, _)) = sets.get(*choice) {
                let scene = *scene;
                super::with(|b| b.apply_env_set(scene, index));
            }
        }
    }
    if st.insp.is_empty() {
        let s = super::with(|b| b.status()).unwrap_or_default();
        ui.text_disabled(if s.is_empty() { "No objects." } else { s.as_str() });
        return;
    }
    ui.set_next_item_width(-1.0);
    ui.input_text("##insp_find", &mut st.insp_filter).hint("Search").build();
    let needle = st.insp_filter.to_lowercase();
    let named = |o: &&objects::EditorObject| {
        needle.is_empty()
            || o.label.to_lowercase().contains(&needle)
            || o.path.iter().flat_map(|f| f.known_as.iter().chain([&f.name])).any(|n| n.to_lowercase().contains(&needle))
    };
    let shown: Vec<&objects::EditorObject> = st.insp.iter().filter(named).collect();
    let mut picked = None;
    // Objects a component links to another listed one are shown under it.
    let listed: std::collections::BTreeSet<u64> = shown.iter().map(|o| o.id).collect();
    let mut children: std::collections::BTreeMap<u64, Vec<&objects::EditorObject>> = std::collections::BTreeMap::new();
    for o in shown.iter().filter(|o| o.under.is_some_and(|u| listed.contains(&u))) {
        children.entry(o.under.unwrap_or_default()).or_default().push(o);
    }
    let top: Vec<&objects::EditorObject> = shown.iter().copied().filter(|o| !o.under.is_some_and(|u| listed.contains(&u))).collect();
    ui.child_window("insp_tree").build(ui, || {
        // Rows packed close, as in a scene tree.
        let _tight = ui.push_style_var(dear_imgui_rs::StyleVar::ItemSpacing([6.0, 1.0]));
        object_tree(ui, &top, &children, 0, !needle.is_empty(), st.insp_sel, &mut picked)
    });
    let Some(o) = picked else { return };
    let (id, kind) = (o.id, o.kind);
    st.insp_sel = Some(id);
    let details = match kind {
        "Actor" => {
            st.document.select(id, o.path.last().map_or("", |f| f.name.as_str()), &Project::current(&st.mod_name));
            Details::Selection
        }
        // An actor the game spawned: selected as a click on it in the world selects it.
        "Runtime" => {
            st.document.select_runtime(id);
            Details::Selection
        }
        _ => Details::Object(id),
    };
    show_details(st, details);
}

/// The fields of an object of the Outliner that is not an actor.
fn inspector_fields(ui: &Ui, id: u64) {
    for f in super::with(|b| b.fields(id)).unwrap_or_default() {
        // The game editor's label where known, with the parameter's own name after it.
        let title = match &f.label {
            Some(l) if *l != f.name => format!("{l} ({})", f.name),
            _ => f.name.clone(),
        };
        // An agl parameter is edited in place: the running game reads it from its next read on.
        let set = |v: crate::profile::libs::agl::utl::parameter::ParamValue| {
            if let Some(h) = f.hash {
                super::with(|b| b.set_param(id, h, v));
            }
        };
        let label = format!("{title}##{:x}{}", id, f.name);
        let (lo, hi) = f.range.unwrap_or((0.0, 0.0));
        match f.value {
            FieldValue::Bool(mut v) if f.hash.is_some() => {
                if ui.checkbox(&label, &mut v) {
                    set(crate::profile::libs::agl::utl::parameter::ParamValue::Bool(v));
                }
            }
            FieldValue::Int(v) if f.hash.is_some() => {
                let mut i = v as i32;
                if ui.drag_int_config(&label).range(lo as i32, hi as i32).build(ui, &mut i) {
                    set(crate::profile::libs::agl::utl::parameter::ParamValue::Int(i));
                }
            }
            FieldValue::Float(mut v) if f.hash.is_some() => {
                let speed = if f.range.is_some() { (hi - lo) / 200.0 } else { (v.abs() / 100.0).max(0.001) };
                if ui.drag_float_config(&label).range(lo, hi).speed(speed).build(ui, &mut v) {
                    set(crate::profile::libs::agl::utl::parameter::ParamValue::F32(v));
                }
            }
            FieldValue::Vec3(mut v) if f.hash.is_some() => {
                if ui.drag_float3(&label, &mut v) {
                    set(crate::profile::libs::agl::utl::parameter::ParamValue::Vec(v.to_vec()));
                }
            }
            FieldValue::Vec2(mut v) if f.hash.is_some() => {
                if ui.drag_float2(&label, &mut v) {
                    set(crate::profile::libs::agl::utl::parameter::ParamValue::Vec(v.to_vec()));
                }
            }
            FieldValue::Vec4(mut v) if f.hash.is_some() => {
                if ui.drag_float4(&label, &mut v) {
                    set(crate::profile::libs::agl::utl::parameter::ParamValue::Vec(v.to_vec()));
                }
            }
            FieldValue::Color(mut v) if f.hash.is_some() => {
                if ui.color_edit4(&label, &mut v) {
                    set(crate::profile::libs::agl::utl::parameter::ParamValue::Vec(v.to_vec()));
                }
            }
            FieldValue::Vec2(v) => ui.text(format!("{title}: [{}, {}]", v[0], v[1])),
            FieldValue::Vec4(v) | FieldValue::Color(v) => ui.text(format!("{title}: [{}, {}, {}, {}]", v[0], v[1], v[2], v[3])),
            FieldValue::Bool(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Int(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Float(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Vec3(v) => ui.text(format!("{title}: [{}, {}, {}]", v[0], v[1], v[2])),
            FieldValue::Text(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Opaque(v) => ui.text_disabled(format!("{title}: {v}")),
        }
    }
}

/// The objects as a tree of their folders. `objs` is a run of objects sharing their first `depth` folders; `open`
/// has them all open; `sel` is the selected object's id.
fn object_tree<'a>(
    ui: &Ui,
    objs: &[&'a objects::EditorObject],
    children: &std::collections::BTreeMap<u64, Vec<&'a objects::EditorObject>>,
    depth: usize,
    open: bool,
    sel: Option<u64>,
    picked: &mut Option<&'a objects::EditorObject>,
) {
    let mut i = 0;
    while i < objs.len() {
        let Some(folder) = objs[i].path.get(depth) else {
            object_leaf(ui, objs[i], children, &objs[i].label, sel, picked);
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
            object_tree(ui, &objs[i..end], children, depth + 1, open, sel, picked);
        }
        i = end;
    }
}

/// An object of the tree, and under it those linked to it (named by their kind, as they sit outside their folders).
fn object_leaf<'a>(
    ui: &Ui,
    o: &'a objects::EditorObject,
    children: &std::collections::BTreeMap<u64, Vec<&'a objects::EditorObject>>,
    label: &str,
    sel: Option<u64>,
    picked: &mut Option<&'a objects::EditorObject>,
) {
    let at = ui.cursor_screen_pos();
    let text = format!("{}{label}###{:x}", icon_pad(ui, &o.icon), o.id);
    match children.get(&o.id) {
        None => {
            if ui.selectable_config(text).selected(sel == Some(o.id)).build() {
                *picked = Some(o);
            }
            draw_icon(ui, &o.icon, at);
        }
        Some(under) => {
            let node = ui.tree_node_config(text).open_on_arrow(true).span_avail_width(true).selected(sel == Some(o.id)).push();
            if ui.is_item_clicked() && !ui.is_item_toggled_open() {
                *picked = Some(o);
            }
            draw_icon(ui, &o.icon, [at[0] + ui.tree_node_to_label_spacing(), at[1]]);
            if let Some(_node) = node {
                for c in under {
                    let kind = c.path.last().map_or("", |f| f.name.as_str());
                    object_leaf(ui, c, children, &format!("{kind}  {}", c.label), sel, picked);
                }
            }
        }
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

/// A short one-line display of a BYML value shown read-only (binary data, null).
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
pub(crate) fn field_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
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

/// An editable widget for one value, by its BYML type; returns the new value iff the user changed it. Widget ids are
/// namespaced with `##dyn`, so the visible label stays the key; binary data and null are shown, not edited.
pub(crate) fn dynamic_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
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
// The Outliner's map file: opening and saving map files through the game (editor::bcett).
// ---------------------------------------------------------------------------

/// What the game did for the editor.
enum Done {
    /// A map file opened (its path), with what was staged then.
    Opened(String, Result<(Byml, ModBuilder), String>),
    /// What was saved (the document as written), and the map files the running game could not be given.
    Saved(Result<(Document, Vec<String>), String>),
    /// A stage saved under a new name (its name).
    StageSaved(Result<String, String>),
    /// A change taken out of the mod: what is to be saved now.
    TakenOut(Result<ModBuilder, String>),
}

impl State {
    /// Has `revert` take something out of the mod, on the game's thread; saved with the rest. It gets what is to be saved and
    /// where an entry's map file is placed, by the entry's hash.
    fn take_out(&mut self, revert: impl FnOnce(&Project, &mut ModBuilder, &dyn Fn(u64) -> Option<[f32; 12]>) -> Result<(), String> + Send + 'static) {
        if self.pending.is_some() {
            self.status = "Busy: the game has not answered the last request yet".to_string();
            return;
        }
        let (mut out, project) = (self.out.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
            let placed = |hash| super::with(|b| b.map_entry(hash)).flatten().map(|e| e.placed);
            let _ = done.send(Done::TakenOut(revert(&project, &mut out, &placed).map(|()| out)));
        });
        self.pending = Some(answer);
    }

    fn load(&mut self) {
        self.read_map(self.path.clone());
    }

    /// Has the game read the map file `path`, as it is to be saved; what was changed in the one loaded before is staged
    /// first, as it is still to be saved.
    fn read_map(&mut self, path: String) {
        if self.pending.is_some() {
            self.status = "Busy: the game has not answered the last request yet".to_string();
            return;
        }
        let changed = self.doc.clone().filter(|_| self.doc_changed).map(|d| (self.doc_path.clone(), d));
        let (mut out, project) = (self.out.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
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
                if std::mem::take(&mut self.test_when_saved) {
                    self.start_test();
                }
                // Changes made while the game was saving stay to be saved.
                let (taken, doc) = self.saving.take().unwrap_or_default();
                self.out.remove_saved(&taken);
                self.doc_changed = self.doc_changed && doc.as_ref() != self.doc.as_ref();
                self.document.saved_as(&written);
                self.documents.saved(std::mem::take(&mut self.saving_documents));
                crate::profile::engines::modulesystem::terrain::sculpt::mark_saved();
                self.changes.read_again();
                self.status = if missing.is_empty() {
                    "Saved.".to_string()
                } else {
                    format!("Saved, but the running game was not given {}.", missing.join(", "))
                };
                if self.doc.is_some() && !self.doc_changed {
                    self.read_map(self.doc_path.clone());
                }
            }
            Done::TakenOut(Ok(out)) => {
                self.out = out;
                self.changes.read_again();
            }
            Done::TakenOut(Err(e)) => self.status = format!("Not reverted: {e}"),
            Done::StageSaved(Ok(name)) => {
                self.changes.read_again();
                self.status = format!("Saved the stage {name}; it is in the game from the next start.");
            }
            Done::StageSaved(Err(e)) => self.status = format!("Stage not saved: {e}"),
            Done::Saved(Err(e)) => {
                self.saving = None;
                self.test_when_saved = false;
                self.status = format!("Not saved: {e}");
            }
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
        self.document.unsaved() + crate::profile::engines::modulesystem::terrain::sculpt::unsaved() as usize + self.doc_changed as usize + self.out.len() + taken_out(&self.out).count() + self.documents.open.iter().filter(|d| d.changed()).count() + self.params.changed().len()
    }

    /// Has the game write the stage the editor shows into the mod under the name in the File menu, with the changes made
    /// to it; the stage itself stays as it was in the mod, its changes unsaved.
    fn save_as_new_stage(&mut self) {
        if self.pending.is_some() {
            self.status = "Busy: the game has not answered the last request yet".to_string();
            return;
        }
        let Some(scene) = super::new_stage::scene_of_files(self.document.map_files()) else {
            self.status = "Not saved: the editor shows no single stage".to_string();
            return;
        };
        let name = self.new_stage.clone();
        let changed = self.doc.clone().filter(|_| self.doc_changed).map(|d| (self.doc_path.clone(), d));
        let (mut edited, document, project) = (self.out.clone(), self.document.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
            let saved = (|| {
                // The changes in a copy of what is to be saved: the stage's own files stay as they are.
                if let Some((file, doc)) = &changed {
                    bcett::stage(&mut edited, &project, file, doc)?;
                }
                document.stage(&mut edited, &project)?;
                let mut out = ModBuilder::default();
                super::new_stage::stage(&mut out, &edited, &project, &scene, &name)?;
                project.save(&out)?;
                Ok(name)
            })();
            let _ = done.send(Done::StageSaved(saved));
        });
        self.pending = Some(answer);
    }

    /// Saves what is unsaved, then starts the game again to go back to where the editor is.
    fn test(&mut self) {
        if self.unsaved() > 0 {
            self.save();
            self.test_when_saved = self.pending.is_some();
        } else {
            self.start_test();
        }
    }

    fn start_test(&self) {
        let stage = super::new_stage::scene_of_files(self.document.map_files());
        crate::profile::game_thread::post_between_frames(|| {
            if let Err(e) = super::test_run::start(super::test_run::here(stage)) {
                println!("[!] Editor: not tested: {e}");
            }
        });
    }

    /// Has the game write everything changed into the mod.
    fn save(&mut self) {
        if self.unsaved() == 0 {
            self.status = "Not saved: nothing was changed".to_string();
            return;
        }
        if self.pending.is_some() {
            self.status = "Busy: the game has not answered the last request yet".to_string();
            return;
        }
        let changed = self.doc.clone().filter(|_| self.doc_changed).map(|d| (self.doc_path.clone(), d));
        let documents = self.documents.changes();
        self.saving_documents = self.documents.changes();
        let params = self.params.changed();
        self.params.saved();
        self.saving = Some((self.out.clone(), changed.as_ref().map(|(_, d)| d.clone())));
        let (mut out, document, project) = (self.out.clone(), self.document.clone(), Project::current(&self.mod_name));
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
            let saved = (|| {
                // The map file first: the actors' changes go into it where it is theirs.
                if let Some((file, doc)) = &changed {
                    bcett::stage(&mut out, &project, file, doc)?;
                }
                for change in &documents {
                    super::documents::stage(&mut out, &project, change)?;
                }
                for (pack, file, doc) in &params {
                    super::asset_save::stage_in(&mut out, &project, pack, file, doc)?;
                }
                document.stage(&mut out, &project)?;
                project.save(&out)?;
                let missing = bcett::show(&project, &out, &|file, size| {
                    super::with(|b| b.allow_file_size(file, size)).unwrap_or(false)
                });
                super::live_edits::saved(document.moved(), &missing);
                Ok((document, missing))
            })();
            let _ = done.send(Done::Saved(saved));
        });
        self.pending = Some(answer);
    }
}
