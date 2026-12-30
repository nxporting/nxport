// The map editor of ModuleSystem games: what it lists of the running game (the parameter::env objects of each model scene, through
// the scene slots and each scene's EnvObjMgr, and the actors placed from the map files), what it asks of it, and how it
// finds what is under the mouse (picking, drawn_object); its document of map entries and the map files they are saved to
// (document, bcett, journal), edit mode (session), and its tools in the workspace (ui, host/workspace). Each game's
// profile gives the addresses (`Addrs`).

mod actor_pack;
pub mod actor_types;
pub mod actor_params;
pub mod banc_primitive;
pub mod asset_save;
pub mod bcett;
pub mod ai_graph;
pub mod node_graph;
pub mod graph_layout;
pub mod bphsc;
pub mod byml;
pub mod camera;
pub mod component_view;
pub mod debug_draw;
pub mod depths_light;
pub mod documents;
pub mod drawn_object;
pub mod freeze;
pub mod ground_collision;
pub mod ground_materials;
pub mod ground_palette;
pub mod height_edit;
pub mod material_edit;
pub mod material_save;
pub mod height_save;
pub mod reset;
pub mod live_edits;
pub mod load_around;
pub mod main_view;
mod model_bind_view;
mod mesh_refine;
pub mod model_view;
pub mod assets;
pub mod objects;
pub mod navmesh_draw;
pub mod nav_obstacles;
pub mod new_stage;
pub mod pack_catalog;
pub mod physics_draw;
mod physics_params;
pub mod picking;
pub mod saved_additions;
pub mod sculpt;
pub mod session;
pub mod systems;
pub mod test_run;
mod tool_icon;
pub mod world_ray;

// The editor's windows in the workspace. The rest of the editor uses no imgui and no host code, and no files but the mod's.
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub mod ui;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod actor_panel;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod documents_panel;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod assets_panel;
mod browse;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub mod event_flow;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod document;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod gizmo;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod journal;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub mod mod_changes;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod changes_panel;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod mod_problems;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod links;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod palette;
mod actor_icon;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod sculpt_panel;
mod model_panel;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod rails;

use crate::profile::engines::modulesystem::engine::banc::placement_mgr::PlacementMgr;
use crate::profile::engines::modulesystem::engine::banc::pre_actor::{PreActor, Snapshot};
use crate::profile::libs::agl::utl::parameter::{self, ParamValue};
use crate::profile::libs::gsys::model_scene::{ModelScene, SceneSlots};
use crate::profile::libs::agl::lyr::renderer::Renderer;
use self::objects::{CameraDrag, EditorObject, Field, FieldValue, Flight, Folder, Picked, PlacedActor, View};
use crate::profile::engines::modulesystem::engine::banc::banc_module::MapEntry;
use crate::profile::libs::sead::transform::Transform;

/// What the game's profile gives the editor.
pub struct Addrs {
    /// What the player knows an actor type as.
    pub known_as: fn(&str) -> Option<String>,
}

/// How many times as fast the free camera flies in a hurry.
const FAST: f32 = 4.0;

static EDITOR: std::sync::OnceLock<ModuleSystemEditor> = std::sync::OnceLock::new();

/// Sets the editor up for the running game, with its addresses (once, by the game's profile).
pub fn install(addrs: Addrs) {
    if EDITOR.set(ModuleSystemEditor { addrs }).is_ok() {
        crate::profile::game_thread::each_frame(freeze::update);
        crate::profile::game_thread::between_frames(sculpt::step);
        #[cfg(nx_runtime)]
        test_run::install();
    }
}

/// Runs `f` with the editor, once the game's profile has set it up.
pub fn with<R>(f: impl FnOnce(&ModuleSystemEditor) -> R) -> Option<R> {
    EDITOR.get().map(f)
}

/// Whether the running game has the editor.
pub fn is_installed() -> bool {
    EDITOR.get().is_some()
}

pub struct ModuleSystemEditor {
    addrs: Addrs,
}

impl ModuleSystemEditor {
    /// The live gsys::ModelScene of each scene slot (empty slots skipped), with the slot index.
    fn scenes(&self) -> Vec<(u64, u64)> {
        SceneSlots::instance().map(|s| s.scenes().into_iter().map(|(i, m)| (i, m.0)).collect()).unwrap_or_default()
    }
}

impl ModuleSystemEditor {
    pub fn status(&self) -> String {
        if self.scenes().is_empty() {
            "ModuleSystem: no model scene yet (enter gameplay)".to_string()
        } else {
            "ModuleSystem: model scenes live".to_string()
        }
    }

    pub fn objects(&self) -> Vec<EditorObject> {
        let mut out = Vec::new();
        for (slot, scene) in self.scenes() {
            let scene_folder = Folder { name: format!("scene {slot}"), icon: None, known_as: None };
            for folder in ModelScene(scene).env_obj_mgr().map(|m| m.tree()).unwrap_or_default() {
                let type_folder = Folder { name: folder.name, icon: Some(parameter::ENV_TYPE_LIST_ICON.to_string()), known_as: None };
                for (label, id) in folder.objs {
                    out.push(EditorObject {
                        id,
                        kind: "EnvObj",
                        label,
                        path: vec![scene_folder.clone(), type_folder.clone()],
                        icon: folder.obj_icon.clone(),
                        under: None,
                    });
                }
            }
        }
        let actors = Folder { name: "actors".to_string(), icon: None, known_as: None };
        // SAFETY: the editor lists objects on the game's main thread.
        let live = crate::profile::engines::modulesystem::engine::actor::actor_mgr::ActorMgr::instance().map(|m| unsafe { m.placed() });
        let mut placed: Vec<_> = live
            .unwrap_or_default()
            .into_iter()
            .chain(live_edits::all().into_iter().filter_map(|p| p.spawned()))
            .map(|s| (crate::profile::engines::modulesystem::engine::actor::host_io_node_category_setting::group(&s.type_name), s))
            .collect();
        // In the order of the groups, and those in none last.
        placed.sort_by_key(|(group, _)| group.map_or(usize::MAX, |g| g.0));
        for (group, s) in placed {
            // Where it is tells the actors of a type apart.
            let known_as = (self.addrs.known_as)(&s.type_name);
            let of_type = Folder { name: s.type_name, icon: None, known_as };
            let [x, y, z] = s.position;
            out.push(EditorObject {
                id: s.pre_actor,
                kind: "Actor",
                label: format!("{x:.0}, {y:.0}, {z:.0}"),
                path: match group {
                    Some((_, group)) => vec![actors.clone(), Folder { name: group.to_string(), icon: None, known_as: None }, of_type],
                    None => vec![actors.clone(), of_type],
                },
                icon: None,
                under: None,
            });
        }
        // The actors the game spawned at run time (the player, effects, ...): no map entry, by their type.
        let runtime = Folder { name: "runtime".to_string(), icon: None, known_as: None };
        use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
        let mut spawned: Vec<(String, u64, [f32; 3])> = Vec::new();
        if let Some(mgr) = crate::profile::engines::modulesystem::engine::actor::actor_mgr::ActorMgr::instance() {
            // SAFETY: the editor lists objects on the game's main thread.
            unsafe {
                mgr.each(|a| {
                    if a.map_entry().is_none() && !Actor(a.0).is_going() {
                        spawned.push((Actor(a.0).name().unwrap_or_else(|| "?".to_string()), a.0, Actor(a.0).position().unwrap_or_default()));
                    }
                })
            };
        }
        spawned.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        for (name, actor, [x, y, z]) in spawned {
            out.push(EditorObject {
                id: actor,
                kind: "Runtime",
                label: format!("{x:.0}, {y:.0}, {z:.0}"),
                path: vec![runtime.clone(), Folder { name, icon: None, known_as: None }],
                icon: None,
                under: None,
            });
        }
        // What the actors' components link: each shown under the actor it hangs from.
        let actor_of = |o: &EditorObject| match o.kind {
            "Actor" => crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor(o.id).actor(),
            "Runtime" => Some(o.id),
            _ => None,
        };
        let ids: std::collections::BTreeMap<u64, u64> = out.iter().filter_map(|o| Some((actor_of(o)?, o.id))).collect();
        let under = component_view::shown_under(&ids.keys().copied().collect::<Vec<_>>());
        for o in out.iter_mut() {
            o.under = actor_of(o).and_then(|a| under.get(&a)).and_then(|p| ids.get(p)).copied();
        }
        out
    }

    pub fn file(&self, path: &str) -> Option<Vec<u8>> {
        Some(crate::profile::engines::modulesystem::ares::Handle::load(path)?.data().to_vec())
    }

    pub fn file_in_archive(&self, archive: &str, path: &str) -> Option<Vec<u8>> {
        Some(crate::profile::engines::modulesystem::ares::Handle::load(archive)?.archive()?.get_file(path)?.to_vec())
    }

    pub fn allow_file_size(&self, path: &str, size: u32) -> bool {
        crate::profile::engines::modulesystem::ares::SizeTable::instance().is_some_and(|t| t.allow(path, size))
    }

    pub fn env_sets(&self) -> Vec<(u64, String, Vec<(u32, String)>, Option<u32>)> {
        // The main scene only: the game takes an environment object of the second one's own env set for granted
        // (it draws its cube maps with it), which the others do not all have.
        self.scenes()
            .into_iter()
            .filter(|&(slot, _)| slot == 0)
            .map(|(slot, scene)| {
                let env = ModelScene(scene).env();
                (scene, format!("scene {slot}"), env.map(|e| e.env_sets()).unwrap_or_default(), env.and_then(|e| e.active_env_set()))
            })
            .collect()
    }

    /// None where the game's debug drawing is not set up.
    pub fn primitives_shown(&self) -> Option<bool> {
        debug_draw::AT.get()?;
        Some(crate::profile::engines::modulesystem::editor::debug_draw::shown())
    }

    pub fn show_primitives(&self, on: bool) {
        crate::profile::engines::modulesystem::editor::debug_draw::show(on);
    }

    /// None where the game's map mask cannot be shown lit.
    pub fn depths_lit(&self) -> Option<bool> {
        depths_light::LIGHT.get().map(|l| (l.shown)())
    }

    pub fn light_depths(&self, on: bool) {
        if let Some(l) = depths_light::LIGHT.get() {
            (l.set)(on);
        }
    }

    pub fn mark_runtime(&self, actor: Option<u64>) {
        crate::profile::engines::modulesystem::editor::picking::mark_runtime(actor);
    }

    pub fn mark_selected(&self, actor: Option<(u64, u64)>) {
        crate::profile::engines::modulesystem::editor::debug_draw::select(actor);
    }

    /// The game's editor camera; where it has none, agl's layer debug cameras.
    pub fn free_camera(&self) -> Option<bool> {
        camera::CAMERA.get().and_then(|c| (c.state)()).or_else(|| Renderer::instance()?.debug_camera_state())
    }

    pub fn set_free_camera(&self, on: bool) {
        crate::profile::game_thread::post_between_frames(move || match camera::CAMERA.get().filter(|c| (c.state)().is_some()) {
            Some(c) => (c.set)(on),
            None => {
                if let Some(r) = Renderer::instance() {
                    r.set_debug_camera_state(on);
                }
            }
        });
    }

    pub fn fly_camera(&self, flight: Option<Flight>) {
        use crate::profile::libs::agl::utl::dev_tools::{ControlType, DevTools, Held};
        crate::profile::game_thread::post_between_frames(move || match flight {
            Some(Flight { turn, go, rise, away, orbit, speed, fast }) => {
                let speed = if fast { speed * FAST } else { speed };
                DevTools::hold(if orbit { ControlType::Orbit } else { ControlType::Fly }, Held { turn, go, rise, away, speed })
            }
            None => DevTools::hold(ControlType::Orbit, Held::default()),
        });
    }

    pub fn load_around_camera(&self, on: bool) {
        crate::profile::game_thread::post(move || load_around::set(on.then(|| (camera::CAMERA.get()?.eye)()).flatten()));
    }

    pub fn add_entry(&self, from: u64, hash: u64, transform: Transform) {
        crate::profile::game_thread::post(move || live_edits::add(from, hash, &transform));
    }

    /// Adds an entry of a type the game's map files do not have in this place, as the map loader spawns one: `fields` are its
    /// entry's fields besides its name, hash and place.
    pub fn add_new_entry(&self, type_name: String, hash: u64, transform: Transform, fields: std::collections::BTreeMap<String, byml::Byml>) {
        crate::profile::game_thread::post(move || live_edits::add_new(&type_name, hash, &transform, &fields));
    }

    /// Where the ray through the centre of the Game window meets the world, and the map file entries added there go to,
    /// answered on `reply`.
    pub fn map_file_at_view_centre(&self, reply: std::sync::mpsc::Sender<Result<([f32; 3], MapEntry), String>>) {
        self.map_file_on_ray(None, reply);
    }

    /// The same for the ray from the view's eye along `way` (a place of the picture), as `view` showed it: where it meets
    /// the world, and the map file of the place.
    pub fn map_file_on_ray(&self, ray: Option<(View, [f32; 3])>, reply: std::sync::mpsc::Sender<Result<([f32; 3], MapEntry), String>>) {
        crate::profile::game_thread::post_between_frames(move || {
            let answer = (|| {
                let (view, way) = match ray {
                    Some(r) => r,
                    None => {
                        let view = with(|b| b.view()).flatten().ok_or("The camera's view is not known yet.")?;
                        let way = view.ahead();
                        (view, way)
                    }
                };
                let at = world_ray::along(&view, way)?.point;
                Ok((at, live_edits::map_file_near(at)?))
            })();
            let _ = reply.send(answer);
        });
    }

    pub fn place_entry(&self, hash: u64, transform: Transform) {
        crate::profile::game_thread::post(move || live_edits::place(hash, &transform));
    }

    /// The camera the picture on screen was drawn from (so handles drawn over it stay on what it shows), else the
    /// camera's live state.
    pub fn view(&self) -> Option<crate::profile::engines::modulesystem::editor::objects::View> {
        main_view::drawn_view().or_else(|| (camera::CAMERA.get()?.view)())
    }

    /// Where the selected runtime actor is placed, if it was made from a placement (see live_edits::runtime_placement).
    pub fn runtime_placed(&self, actor: u64) -> Option<live_edits::RuntimePlaced> {
        live_edits::runtime_placed(actor)
    }

    pub fn place_runtime(&self, actor: u64, transform: Transform) {
        crate::profile::game_thread::post(move || live_edits::place_runtime(actor, &transform));
    }

    pub fn put_all_back(&self) {
        crate::profile::game_thread::post(live_edits::put_all_back);
    }

    pub fn pick(&self, at: [f32; 2]) {
        crate::profile::game_thread::post(move || crate::profile::engines::modulesystem::editor::picking::pick(at));
    }

    pub fn picked(&self) -> Option<Option<Picked>> {
        crate::profile::engines::modulesystem::editor::picking::picked()
    }

    pub fn take_out_entry(&self, hash: u64) {
        crate::profile::game_thread::post(move || live_edits::take_out(hash));
    }

    pub fn put_back_entry(&self, hash: u64) {
        crate::profile::game_thread::post(move || live_edits::put_back(hash));
    }

    pub fn added_entry(&self, hash: u64) -> Option<u64> {
        live_edits::added(hash).map(|p| p.0)
    }

    /// None where the game's pause manager is not known.
    pub fn frozen(&self) -> Option<bool> {
        crate::profile::engines::modulesystem::engine::system::pause_mgr::AT.get()?;
        Some(freeze::frozen())
    }

    /// Whether the game has a reset to as placed.
    pub fn can_reset(&self) -> bool {
        reset::RESET.get().is_some()
    }

    /// Puts the world back as placed, with the game's own reset.
    pub fn reset_to_placement(&self) {
        crate::profile::game_thread::post(|| {
            if let Some(f) = reset::RESET.get() {
                if !f() {
                    println!("[!] Editor: the game cannot reset now");
                }
            }
        });
    }

    pub fn freeze(&self, on: bool) {
        if freeze::want(on) {
            crate::profile::game_thread::post(freeze::apply);
        }
    }

    pub fn drag_camera(&self, what: CameraDrag, by: [f32; 2]) {
        use crate::profile::libs::agl::utl::dev_tools::Drag;
        let what = match what {
            CameraDrag::Pan => Drag::Pan,
            CameraDrag::Rotate => Drag::Rotate,
            CameraDrag::Dolly => Drag::Dolly,
        };
        // The debug camera is seen from before the free camera.
        crate::profile::game_thread::post_between_frames(move || match Renderer::instance().and_then(|r| r.debug_camera_state()) {
            Some(true) => {
                if let Some(r) = Renderer::instance() {
                    r.drag_debug_cameras(what, by);
                }
            }
            _ => {
                if let Some(c) = camera::CAMERA.get() {
                    (c.drag)(what, by);
                }
            }
        });
    }

    pub fn apply_env_set(&self, scene: u64, index: u32) {
        crate::profile::game_thread::post(move || {
            // The scene may have been replaced since the editor listed it (an area change): apply only to a live one.
            let live = SceneSlots::instance().is_some_and(|s| s.scenes().iter().any(|&(_, m)| m.0 == scene));
            if let Some(env) = ModelScene(scene).env().filter(|_| live) {
                env.apply_env_set(index);
            }
        });
    }

    pub fn fields(&self, id: u64) -> Vec<Field> {
        if PlacementMgr::instance().is_some() && is_entry(id) {
            return PreActor(id).read().map(pre_actor_fields).unwrap_or_default();
        }
        parameter::ParameterObj(id).params().into_iter().filter_map(param_field).collect()
    }

    /// Writes a parameter of the object `id` (an agl ParameterObj: an env object's, ...) found by its name hash, on the
    /// game's thread, where the game reads it: the running game uses the value from its next read on.
    pub fn set_param(&self, id: u64, hash: u32, value: ParamValue) {
        let scenes = self.scenes();
        crate::profile::game_thread::post(move || {
            // An env object takes its values from its manager's env-set archive whenever the set is applied: the value
            // goes there, and the set is applied again. Else (another kind of object) into the object itself.
            let obj = parameter::ParameterObj(id);
            let name = obj.params().into_iter().find(|p| p.name_hash() == Some(crate::profile::libs::sead::hash_crc32::calc_hash(b"name")));
            if let Some(ParamValue::Text(name)) = name.and_then(|p| p.value()).filter(|v| matches!(v, ParamValue::Text(t) if !t.is_empty())) {
                for (_, scene) in &scenes {
                    let Some(mgr) = ModelScene(*scene).env_obj_mgr() else { continue };
                    let list = mgr.list().and_then(|l| l.lists().into_iter().find(|t| t.objs().iter().any(|o| o.0 == id)));
                    if let Some(ty) = list.and_then(|l| l.name_hash()) {
                        if mgr.set_in_resource(ty, &name, hash, &value) {
                            return;
                        }
                    }
                }
            }
            if let Some(p) = obj.params().into_iter().find(|p| p.name_hash() == Some(hash)) {
                p.set_value(&value);
            }
        });
    }

    pub fn placed_actor(&self, id: u64) -> Option<PlacedActor> {
        is_entry(id).then_some(())?;
        let p = PreActor(id).read()?;
        Some(PlacedActor { hash: p.hash, transform: p.transform, spawned: p.position.is_some() })
    }

    /// The PreActor of the entry `hash`, where its map file is loaded (or it was added).
    pub fn entry(&self, hash: u64) -> Option<u64> {
        live_edits::find(hash).map(|p| p.0)
    }

    pub fn map_entry(&self, hash: u64) -> Option<MapEntry> {
        crate::profile::engines::modulesystem::engine::banc::banc_module::BancModule::instance()?.map_entry(hash)
    }

    pub fn set_transform(&self, id: u64, hash: u64, transform: Transform) {
        crate::profile::game_thread::post(move || {
            let ours = is_entry(id);
            let p = PreActor(id);
            if ours && p.hash() == Some(hash) {
                let was = p.transform();
                p.set_transform(&transform);
                live_edits::moved(p, hash, &transform, was);
            } else {
                // One just added, or whose map file was unloaded since.
                live_edits::place(hash, &transform);
            }
        });
    }
}

/// Whether `id` is a PreActor of a loaded map file, or one added; where the PlacementMgr keeps records, a record a live
/// actor was made from (the editor lists no others). On the game's thread.
fn is_entry(id: u64) -> bool {
    match PlacementMgr::instance() {
        Some(mgr) => mgr.contains(PreActor(id)) || live_edits::all().contains(&PreActor(id)),
        None => crate::profile::engines::modulesystem::engine::banc::placement_mgr::RECORD_AT.get().is_some() && PreActor(id).actor().is_some(),
    }
}

/// One Parameter node as a field: its name (resolved from the game's own rodata, else the raw hash) and typed value.
fn param_field(n: parameter::ParameterBase) -> Option<Field> {
    let (ty, v) = (n.shape()?.ty, n.value()?);
    let hash = n.name_hash();
    let name = hash.map(|h| parameter::ParameterBase::resolve_name(h).unwrap_or_else(|| format!("{h:#010x}"))).unwrap_or_else(|| "?".into());
    let text = hash.map(crate::profile::libs::agl::utl::labels::lookup).unwrap_or_default();
    let value = match v {
        ParamValue::Bool(b) => FieldValue::Bool(b),
        ParamValue::F32(f) => FieldValue::Float(f),
        ParamValue::Int(i) => FieldValue::Int(i as i64),
        ParamValue::Vec(c) if c.len() == 2 => FieldValue::Vec2([c[0], c[1]]),
        ParamValue::Vec(c) if c.len() == 3 => FieldValue::Vec3([c[0], c[1], c[2]]),
        ParamValue::Vec(c) if c.len() == 4 && ty == parameter::ParamType::Color => FieldValue::Color([c[0], c[1], c[2], c[3]]),
        ParamValue::Vec(c) if c.len() == 4 => FieldValue::Vec4([c[0], c[1], c[2], c[3]]),
        ParamValue::Vec(c) => FieldValue::Text(c.iter().map(|x| format!("{x:.3}")).collect::<Vec<_>>().join(", ")),
        ParamValue::Text(s) => FieldValue::Text(s),
        ParamValue::Other(e) => FieldValue::Opaque(format!("type {e:#x}")),
    };
    let range = text.min.zip(text.max);
    Some(Field { name, hash, label: text.label, range, value })
}

fn pre_actor_fields(p: Snapshot) -> Vec<Field> {
    let field = |name: &str, value| Field { name: name.to_string(), hash: None, label: None, range: None, value };
    vec![
        field("Hash", FieldValue::Text(format!("{:#018x}", p.hash))),
        field("Position", p.position.map_or(FieldValue::Text("not spawned".into()), FieldValue::Vec3)),
        field("Placed position", FieldValue::Vec3(p.transform.position)),
        field("Scale", FieldValue::Vec3(p.transform.scale)),
    ]
}
