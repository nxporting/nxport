// The map editor's tools in the workspace (host/workspace): its windows and the tabs they are laid out in, its menus (the mod
// being made, File, Edit, and the camera's in View), and what it does each frame: the selection, the
// free camera, the handles and clicks in the game's picture. Map file and Map file entry edit a map file as a whole;
// the Outliner lists the live objects (ModuleSystemEditor reads them), and Details edits the one selected there or in the game (through
// the Document).

use crate::profile::engines::modulesystem::engine::ai::ai_graph::WINDOW as AI_GRAPH;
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

mod clicks;
mod fly;
mod handles;
mod outliner;
mod shown;
pub(crate) mod widgets;

use self::widgets::{draw_icon, icon_pad, vec3};
use crate::profile::libs::byaml::message::field_widget;
use self::handles::handles;
use self::clicks::click_select;
use self::fly::Camera;
use self::shown::{drawn_rails, line_thickness_keys, set_line_thickness, THICKNESS_RANGE};
use crate::profile::engines::modulesystem::engine::physics::{navmesh_draw::NavMeshDraw, physics_draw::PhysicsDraw};
use crate::profile::libs::sead::hostio;
use self::outliner::{inspector_fields, outliner};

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
    visibility: super::debug_draw::Visibility,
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
    /// The actors' parameter files being saved, as they are written.
    saving_params: Vec<(String, String, Byml)>,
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
            visibility: Default::default(),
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
            saving_params: Vec::new(),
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
        Window { id: "ed_visibility", title: "Visibility", side: Side::Left, draw: |ui, _| with(|st| hostio::show(ui, &mut st.visibility)) },
        Window { id: "ed_collision", title: "Collision", side: Side::Left, draw: |ui, _| hostio::show(ui, &mut PhysicsDraw) },
        Window { id: "ed_terrain", title: "Terrain", side: Side::Left, draw: |ui, _| with(|st| terrain(ui, st)) },
        Window { id: "ed_navmesh", title: "Navmesh", side: Side::Left, draw: |ui, _| hostio::show(ui, &mut NavMeshDraw) },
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
    has: |id| match id {
        "ed_terrain" => crate::profile::engines::modulesystem::terrain::tile_tree::AT.get().is_some(),
        _ => true,
    },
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
    if crate::profile::engines::modulesystem::terrain::sculpt_panel::frame(ui, super::with(|b| b.view()).flatten(), st.game, st.game_hovered) {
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

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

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
                self.params.saved(&std::mem::take(&mut self.saving_params));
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
        self.saving_params = params.clone();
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
                crate::profile::engines::modulesystem::engine::banc::live_edits::saved(document.moved(), &missing);
                Ok((document, missing))
            })();
            let _ = done.send(Done::Saved(saved));
        });
        self.pending = Some(answer);
    }
}
