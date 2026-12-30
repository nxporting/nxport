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
use crate::profile::engines::modulesystem::editor::changes::changes_panel;
use super::objects::{self, FieldValue};
use crate::profile::engines::modulesystem::engine::banc::bcett;
use super::document::Document;
use super::gizmo::{Gizmo, Mode, Part, Shape, Snap};
use crate::profile::engines::modulesystem::editor::changes::journal::Journal;
use crate::profile::libs::byaml::byml::Byml;
use crate::horizon::fs::mod_writer::{self, ModBuilder, Project, DEFAULT_MOD};

mod clicks;
mod fly;
mod handles;
mod map_file;
mod menus;
mod mod_choice;
mod outliner;
mod save;
mod shown;
pub(crate) mod widgets;

use self::widgets::{draw_icon, icon_pad, vec3};
use crate::profile::libs::byaml::message::field_widget;
use self::handles::handles;
use self::clicks::click_select;
use self::fly::Camera;
use self::map_file::{map_file, properties};
use self::menus::{menus, status, tools, view};
use self::mod_choice::{ask_mod, mod_menu};
use self::save::Done;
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
    assets: crate::profile::engines::modulesystem::editor::files::assets_panel::Panel,
    documents: crate::profile::engines::modulesystem::editor::files::documents::Documents,
    documents_panel: crate::profile::engines::modulesystem::editor::files::documents_panel::Panel,
    /// The documents' changes a save on its way writes.
    saving_documents: Vec<crate::profile::engines::modulesystem::editor::files::documents::Change>,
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

/// Whether a map file's rails are ones the game has loaded.
fn rails_loaded(rails: &[crate::profile::libs::byaml::byml::Byml]) -> bool {
    match crate::profile::engines::modulesystem::engine::banc::rail_mgr::RailMgr::instance() {
        Some(mgr) => rails.iter().filter_map(crate::profile::engines::modulesystem::engine::banc::rails::hash).any(|h| mgr.has(h)),
        None => true,
    }
}

fn assets(ui: &Ui, st: &mut State) {
    use crate::profile::engines::modulesystem::editor::files::assets_panel::Ask;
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

fn open_document(st: &mut State, key: crate::profile::engines::modulesystem::editor::files::documents::Key, form: Option<crate::profile::engines::modulesystem::editor::files::documents::Form>) {
    st.documents.open(key, form, &st.out, Project::current(&st.mod_name));
    crate::host::workspace::show("ed_asset_view");
}

/// The Documents window: the files open, each in a tab.
fn documents(ui: &Ui, st: &mut State) {
    if let Some(key) = st.documents_panel.draw(ui, &mut st.documents) {
        open_document(st, key, None);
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
                    let placed = placed(c.hash).or((!matches!(c.what, crate::profile::engines::modulesystem::editor::changes::mod_changes::What::Moved | crate::profile::engines::modulesystem::editor::changes::mod_changes::What::Added)).then_some(transform::IDENTITY));
                    let placed = placed.ok_or("go to where it is first: its map file is placed when it is loaded")?;
                    crate::profile::engines::modulesystem::editor::changes::mod_changes::revert_entry(project, out, c, &placed)
                })
            }),
        },
        Some(changes_panel::Ask::RevertFile(file)) => st.take_out(move |project, out, _| crate::profile::engines::modulesystem::editor::changes::mod_changes::revert_file(project, out, &file)),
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
