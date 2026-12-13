// The map editor of ModuleSystem games: what it lists of the running game (the agl::env objects of each model scene, through
// the scene slots and each scene's EnvObjMgr, and the actors placed from the map files), what it asks of it, and how it
// finds what is under the mouse (picking, drawn_object); its document of map entries and the map files they are saved to
// (document, bcett, journal), edit mode (session), and its tools in the workspace (ui, host/workspace). Each game's
// profile gives the addresses (`Addrs`).

mod actor_pack;
pub mod banc_primitive;
pub mod bcett;
pub mod byml;
pub mod debug_draw;
pub mod drawn_object;
pub mod main_view;
pub mod objects;
pub mod picking;
pub mod session;

// The editor's windows in the workspace. The rest of the editor uses no imgui and no host code, and no files but the mod's.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod ui;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod actor_panel;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod document;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod gizmo;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod journal;

use crate::profile::engines::modulesystem::pre_actor;
use crate::profile::libs::agl::{self, ParamValue};
use crate::profile::libs::agl_debug_camera;
use self::objects::{
    CameraDrag, EditorObject, Field, FieldValue, Flight, Folder, MapEntry, PlacedActor, Transform,
};
use crate::guest::memory::{read_u32, read_u64};

/// Where a version of the game keeps what this reads (offsets), given by the game's profile.
pub struct Layout {
    /// Scene slot table of the slot owner.
    pub slot_count: u64,
    pub slot_array: u64,
    pub slot_stride: u64,
    /// gsys::ModelScene embeds its agl::env::EnvObjMgr here.
    pub scene_env_obj_mgr: u64,
    /// The resource manager's table of the memory each file needs: how many, and for each the CRC32 of its path and the size.
    pub resource_sizes: u64,
    pub sizes_count: u64,
    pub sizes: u64,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The layout given; asked for only by what the profile set up after giving it.
fn l() -> &'static Layout {
    LAYOUT.get().expect("editor: no layout given")
}

/// Per-game, per-version addresses (all main+offset) the editor reads the game through.
pub struct Addrs {
    /// Static pointer to the object owning the game's model-scene slots (slot table at +0x48, slot count at +0x40,
    /// 0x60 bytes per slot, the slot's gsys::ModelScene at +0).
    pub scene_slots: usize,
    /// The game's agl::env EnvObj type-info table.
    pub env_type_info: usize,
    /// The editor's icon-name table the EnvObj types index.
    pub env_icon_names: usize,
    /// The function that switches a scene environment to one of its env sets: (env, set, flags, unit).
    pub apply_env_set: usize,
    /// Static pointer to PlacementMgr.
    pub placement_mgr: usize,
    /// Static pointer to BancModule.
    pub banc_module: usize,
    pub pause: crate::profile::engines::modulesystem::engine::system::pause_mgr::Addrs,
    /// Static pointer to the resource manager.
    pub resource_mgr: usize,
    /// What the player knows an actor type as.
    pub known_as: fn(&str) -> Option<String>,
}

/// How far from the camera objects without an actor are listed.
const LIST_DISTANCE: f32 = 200.0;
/// How many times as fast the free camera flies in a hurry.
const FAST: f32 = 4.0;

static EDITOR: std::sync::OnceLock<ModuleSystemEditor> = std::sync::OnceLock::new();

/// Sets the editor up for the running game, with its addresses (once, by the game's profile).
pub fn install(addrs: Addrs) {
    let _ = EDITOR.set(ModuleSystemEditor { addrs });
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
    fn base() -> u64 {
        crate::guest::exec::crash_handler::get_guest_base() as u64
    }

    fn global(offset: usize) -> Option<u64> {
        let base = Self::base();
        (base != 0).then(|| read_u64(base + offset as u64)).flatten().filter(|&m| m != 0)
    }

    fn placement_mgr(&self) -> Option<u64> {
        Self::global(self.addrs.placement_mgr)
    }

    /// The live gsys::ModelScene of each scene slot (empty slots skipped), with the slot index.
    fn scenes(&self) -> Vec<(u64, u64)> {
        Self::scenes_at(self.addrs.scene_slots)
    }

    fn scenes_at(scene_slots: usize) -> Vec<(u64, u64)> {
        let base = Self::base();
        if base == 0 {
            return Vec::new();
        }
        let Some(owner) = read_u64(base + scene_slots as u64).filter(|&o| o != 0) else {
            return Vec::new();
        };
        let (Some(count), Some(slots)) = (read_u32(owner + l().slot_count), read_u64(owner + l().slot_array)) else {
            return Vec::new();
        };
        (0..count.min(64) as u64)
            .filter_map(|i| read_u64(slots + i * l().slot_stride).filter(|&s| s != 0).map(|s| (i, s)))
            .collect()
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
        let type_info = Self::base() + self.addrs.env_type_info as u64;
        let icon_names = Self::base() + self.addrs.env_icon_names as u64;
        let mut out = Vec::new();
        for (slot, scene) in self.scenes() {
            let scene_folder = Folder { name: format!("scene {slot}"), icon: None, known_as: None };
            for folder in agl::env_tree(scene + l().scene_env_obj_mgr, type_info, icon_names) {
                let type_folder = Folder { name: folder.name, icon: Some(agl::ENV_TYPE_LIST_ICON.to_string()), known_as: None };
                for (label, id) in folder.objs {
                    out.push(EditorObject {
                        id,
                        kind: "EnvObj",
                        label,
                        path: vec![scene_folder.clone(), type_folder.clone()],
                        icon: folder.obj_icon.clone(),
                    });
                }
            }
        }
        let actors = Folder { name: "actors".to_string(), icon: None, known_as: None };
        let near = crate::profile::engines::modulesystem::terrain::terrain_edit_camera::eye().map(|eye| (eye, LIST_DISTANCE));
        let mut placed: Vec<_> = self
            .placement_mgr()
            .map(|m| pre_actor::listed(m, near))
            .unwrap_or_default()
            .into_iter()
            .chain(crate::profile::engines::modulesystem::placement_mgr::all().into_iter().filter_map(pre_actor::spawned_one))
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
            });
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
        let Some(table) = Self::global(self.addrs.resource_mgr).and_then(|m| read_u64(m + l().resource_sizes)) else {
            return false;
        };
        let (Some(count), Some(sizes)) = (read_u32(table + l().sizes_count), read_u64(table + l().sizes)) else { return false };
        let hash = crate::profile::libs::sead_hash_crc32::calc_hash(path.as_bytes());
        // Sorted by hash.
        let (mut from, mut to) = (0, count as u64);
        while from < to {
            let middle = (from + to) / 2;
            let at = sizes + middle * 8;
            let Some(h) = read_u32(at) else { return false };
            if h == hash {
                return read_u32(at + 4).is_some_and(|now| now >= size) || crate::guest::memory::write_u32(at + 4, size);
            }
            if h < hash {
                from = middle + 1;
            } else {
                to = middle;
            }
        }
        false
    }

    pub fn env_sets(&self) -> Vec<(u64, String, Vec<(u32, String)>, Option<u32>)> {
        use crate::profile::libs::gsys;
        // The main scene only: the game takes an environment object of the second one's own env set for granted
        // (it draws its cube maps with it), which the others do not all have.
        self.scenes()
            .into_iter()
            .filter(|&(slot, _)| slot == 0)
            .map(|(slot, scene)| (scene, format!("scene {slot}"), gsys::env_sets(scene), gsys::active_env_set(scene)))
            .collect()
    }

    pub fn primitives_shown(&self) -> Option<bool> {
        Some(crate::profile::engines::modulesystem::editor::debug_draw::shown())
    }

    pub fn show_primitives(&self, on: bool) {
        crate::profile::engines::modulesystem::editor::debug_draw::show(on);
    }

    pub fn mark_selected(&self, actor: Option<(u64, u64)>) {
        crate::profile::engines::modulesystem::editor::debug_draw::select(actor);
    }

    pub fn free_camera(&self) -> Option<bool> {
        crate::profile::engines::modulesystem::terrain::terrain_edit_camera::state()
    }

    pub fn set_free_camera(&self, on: bool) {
        crate::profile::game_thread::post_between_frames(move || crate::profile::engines::modulesystem::terrain::terrain_edit_camera::set(on));
    }

    pub fn fly_camera(&self, flight: Option<Flight>) {
        use crate::profile::libs::agl_camera_control::{hold, ControlType, Held};
        crate::profile::game_thread::post_between_frames(move || match flight {
            Some(Flight { turn, go, rise, speed, fast }) => {
                let speed = if fast { speed * FAST } else { speed };
                hold(ControlType::Fly, Held { turn, go, rise, away: 0.0, speed })
            }
            None => hold(ControlType::Orbit, Held::default()),
        });
    }

    pub fn load_around_camera(&self, on: bool) {
        crate::profile::game_thread::post(move || crate::profile::engines::modulesystem::reference_position::set(on.then(crate::profile::engines::modulesystem::terrain::terrain_edit_camera::eye).flatten()));
    }

    pub fn add_entry(&self, from: u64, hash: u64, transform: Transform) {
        crate::profile::game_thread::post(move || crate::profile::engines::modulesystem::placement_mgr::add(from, hash, &transform));
    }

    pub fn place_entry(&self, hash: u64, transform: Transform) {
        crate::profile::game_thread::post(move || crate::profile::engines::modulesystem::placement_mgr::place(hash, &transform));
    }

    pub fn view(&self) -> Option<crate::profile::engines::modulesystem::editor::objects::View> {
        crate::profile::engines::modulesystem::terrain::terrain_edit_camera::view()
    }

    pub fn put_all_back(&self) {
        let mgr = self.addrs.placement_mgr;
        crate::profile::game_thread::post(move || {
            if let Some(mgr) = Self::global(mgr) {
                crate::profile::engines::modulesystem::placement_mgr::put_all_back(mgr);
            }
        });
    }

    pub fn pick(&self, at: [f32; 2]) {
        crate::profile::game_thread::post(move || crate::profile::engines::modulesystem::editor::picking::pick(at));
    }

    pub fn picked(&self) -> Option<Option<u64>> {
        crate::profile::engines::modulesystem::editor::picking::picked()
    }

    pub fn take_out_entry(&self, hash: u64) {
        crate::profile::game_thread::post(move || crate::profile::engines::modulesystem::placement_mgr::take_out(hash));
    }

    pub fn put_back_entry(&self, hash: u64) {
        crate::profile::game_thread::post(move || crate::profile::engines::modulesystem::placement_mgr::put_back(hash));
    }

    pub fn added_entry(&self, hash: u64) -> Option<u64> {
        crate::profile::engines::modulesystem::placement_mgr::added(hash)
    }

    pub fn frozen(&self) -> Option<bool> {
        Some(crate::profile::engines::modulesystem::engine::system::pause_mgr::asked())
    }

    pub fn freeze(&self, on: bool) {
        let addrs = self.addrs.pause;
        if crate::profile::engines::modulesystem::engine::system::pause_mgr::want(on) {
            crate::profile::game_thread::post(move || crate::profile::engines::modulesystem::engine::system::pause_mgr::apply(addrs));
        }
    }

    pub fn drag_camera(&self, what: CameraDrag, by: [f32; 2]) {
        use crate::profile::libs::agl_camera_control::Drag;
        let what = match what {
            CameraDrag::Pan => Drag::Pan,
            CameraDrag::Rotate => Drag::Rotate,
            CameraDrag::Dolly => Drag::Dolly,
        };
        // The debug camera is seen from before the free camera.
        crate::profile::game_thread::post_between_frames(move || match agl_debug_camera::state() {
            Some(true) => agl_debug_camera::drag(what, by),
            _ => crate::profile::engines::modulesystem::terrain::terrain_edit_camera::drag(what, by),
        });
    }

    pub fn apply_env_set(&self, scene: u64, index: u32) {
        let f = Self::base() as usize + self.addrs.apply_env_set;
        let env = scene + crate::profile::libs::gsys::scene_env();
        // flags bit 0: apply now; unit 0, the scene's own data set.
        let scene_slots = self.addrs.scene_slots;
        crate::profile::game_thread::post(move || {
            // The scene may have been replaced since the editor listed it (an area change): apply only to a live one.
            if Self::scenes_at(scene_slots).iter().any(|&(_, s)| s == scene) {
                unsafe { crate::guest::call(f, &[env, index as u64, 1, 0]) };
            }
        });
    }

    pub fn fields(&self, id: u64) -> Vec<Field> {
        if self.placement_mgr().is_some_and(|m| is_entry(m, id)) {
            return pre_actor::read(id).map(pre_actor_fields).unwrap_or_default();
        }
        agl::obj_params(id).into_iter().filter_map(param_field).collect()
    }

    pub fn placed_actor(&self, id: u64) -> Option<PlacedActor> {
        self.placement_mgr().filter(|&m| is_entry(m, id))?;
        let p = pre_actor::read(id)?;
        Some(PlacedActor { hash: p.hash, transform: p.transform, spawned: p.position.is_some() })
    }

    pub fn map_entry(&self, hash: u64) -> Option<MapEntry> {
        pre_actor::map_entry(Self::global(self.addrs.banc_module)?, hash)
    }

    pub fn set_transform(&self, id: u64, hash: u64, transform: Transform) {
        let mgr = self.addrs.placement_mgr;
        crate::profile::game_thread::post(move || {
            // The map file may have been unloaded since: only the same entry.
            let ours = Self::global(mgr).is_some_and(|m| is_entry(m, id));
            if ours && pre_actor::read(id).is_some_and(|p| p.hash == hash) {
                pre_actor::set_transform(id, &transform);
                crate::profile::engines::modulesystem::placement_mgr::moved(id, hash, &transform);
            }
        });
    }
}

/// Whether `id` is a PreActor of a loaded map file, or one added.
fn is_entry(mgr: u64, id: u64) -> bool {
    pre_actor::is_pre_actor(mgr, id) || crate::profile::engines::modulesystem::placement_mgr::all().contains(&id)
}

/// One Parameter node as a field: its name (resolved from the game's own rodata, else the raw hash) and typed value.
fn param_field(n: u64) -> Option<Field> {
    let v = agl::read_value(n)?;
    let hash = agl::name_hash(n);
    let name = hash.map(|h| agl::resolve_name(h).unwrap_or_else(|| format!("{h:#010x}"))).unwrap_or_else(|| "?".into());
    let text = hash.map(crate::profile::libs::agl_labels::lookup).unwrap_or_default();
    let value = match v {
        ParamValue::Bool(b) => FieldValue::Bool(b),
        ParamValue::F32(f) => FieldValue::Float(f),
        ParamValue::Int(i) => FieldValue::Int(i as i64),
        ParamValue::Vec(c) if c.len() == 3 => FieldValue::Vec3([c[0], c[1], c[2]]),
        ParamValue::Vec(c) => FieldValue::Text(c.iter().map(|x| format!("{x:.3}")).collect::<Vec<_>>().join(", ")),
        ParamValue::Text(s) => FieldValue::Text(s),
        ParamValue::Other(e) => FieldValue::Opaque(format!("type {e:#x}")),
    };
    let range = text.min.zip(text.max);
    Some(Field { name, label: text.label, range, value })
}

fn pre_actor_fields(p: pre_actor::PreActor) -> Vec<Field> {
    let field = |name: &str, value| Field { name: name.to_string(), label: None, range: None, value };
    vec![
        field("Hash", FieldValue::Text(format!("{:#018x}", p.hash))),
        field("Position", p.position.map_or(FieldValue::Text("not spawned".into()), FieldValue::Vec3)),
        field("Placed position", FieldValue::Vec3(p.transform.position)),
        field("Scale", FieldValue::Vec3(p.transform.scale)),
    ]
}
