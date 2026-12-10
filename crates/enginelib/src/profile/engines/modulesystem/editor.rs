// The ModuleSystem-shared editor backend (tier 2): reads the running game's live object graph the way the game's own
// (compiled-out) editor did. Shared logic here; each game supplies its address set (tier 3) via `Addrs`. "Re-adding
// the editor": the live objects are resident in retail — this reconnects a front-end to them. Read-only for now.
// Objects: the agl::env EnvObjs (lights, fog, projectors, lens flares) of each model scene, reached through the
// game's scene slots and each scene's EnvObjMgr, and the actors spawned from the map files.

use super::pre_actor;
use crate::profile::libs::agl::{self, ParamValue};
use crate::profile::libs::agl_debug_camera;
use crate::editor::backend::{
    CameraDrag, EditorObject, Field, FieldValue, Flight, Folder, GameEditorBackend, MapEntry, PlacedActor, Transform,
};
use crate::editor::{read_u32, read_u64};

/// Per-game, per-version addresses (all main+offset) the shared backend needs.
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
    /// Static pointer to PreActorMgr.
    pub pre_actor_mgr: usize,
    /// Static pointer to BancModule.
    pub banc_module: usize,
    pub pause: super::pause::Addrs,
    /// Pointer to the static pointer to the actor system.
    pub actor_system: usize,
}

/// Scene slot table of the slot owner.
const SLOT_COUNT: u64 = 0x40;
const SLOT_ARRAY: u64 = 0x48;
const SLOT_STRIDE: u64 = 0x60;
/// gsys::ModelScene embeds its agl::env::EnvObjMgr here.
const SCENE_ENV_OBJ_MGR: u64 = 0x4390;

pub struct ModuleSystemEditor {
    addrs: Addrs,
}

impl ModuleSystemEditor {
    pub fn new(addrs: Addrs) -> Self {
        Self { addrs }
    }

    fn base() -> u64 {
        crate::guest::exec::crash_handler::get_guest_base() as u64
    }

    fn global(offset: usize) -> Option<u64> {
        let base = Self::base();
        (base != 0).then(|| read_u64(base + offset as u64)).flatten().filter(|&m| m != 0)
    }

    fn pre_actor_mgr(&self) -> Option<u64> {
        Self::global(self.addrs.pre_actor_mgr)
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
        let (Some(count), Some(slots)) = (read_u32(owner + SLOT_COUNT), read_u64(owner + SLOT_ARRAY)) else {
            return Vec::new();
        };
        (0..count.min(64) as u64)
            .filter_map(|i| read_u64(slots + i * SLOT_STRIDE).filter(|&s| s != 0).map(|s| (i, s)))
            .collect()
    }
}

impl GameEditorBackend for ModuleSystemEditor {
    fn status(&self) -> String {
        if self.scenes().is_empty() {
            "ModuleSystem: no model scene yet (enter gameplay)".to_string()
        } else {
            "ModuleSystem: model scenes live".to_string()
        }
    }

    fn objects(&self) -> Vec<EditorObject> {
        let type_info = Self::base() + self.addrs.env_type_info as u64;
        let icon_names = Self::base() + self.addrs.env_icon_names as u64;
        let mut out = Vec::new();
        for (slot, scene) in self.scenes() {
            let scene_folder = Folder { name: format!("scene {slot}"), icon: None };
            for folder in agl::env_tree(scene + SCENE_ENV_OBJ_MGR, type_info, icon_names) {
                let type_folder = Folder { name: folder.name, icon: Some(agl::ENV_TYPE_LIST_ICON.to_string()) };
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
        let actors = Folder { name: "actors".to_string(), icon: None };
        let mut placed: Vec<_> = self
            .pre_actor_mgr()
            .map(pre_actor::spawned)
            .unwrap_or_default()
            .into_iter()
            .chain(super::placing::all().into_iter().filter_map(pre_actor::spawned_one))
            .map(|s| (super::actor_category::group(&s.type_name), s))
            .collect();
        // In the order of the groups, and those in none last.
        placed.sort_by_key(|(group, _)| group.map_or(usize::MAX, |g| g.0));
        for (group, s) in placed {
            // Where it is tells the actors of a type apart.
            let Some(p) = pre_actor::read(s.pre_actor) else { continue };
            let of_type = Folder { name: s.type_name, icon: None };
            let [x, y, z] = p.position.unwrap_or(p.transform.position);
            out.push(EditorObject {
                id: s.pre_actor,
                kind: "Actor",
                label: format!("{x:.0}, {y:.0}, {z:.0}"),
                path: match group {
                    Some((_, group)) => vec![actors.clone(), Folder { name: group.to_string(), icon: None }, of_type],
                    None => vec![actors.clone(), of_type],
                },
                icon: None,
            });
        }
        out
    }

    fn env_sets(&self) -> Vec<(u64, String, Vec<(u32, String)>, Option<u32>)> {
        use crate::profile::libs::gsys;
        // The main scene only: the game takes an environment object of the second one's own env set for granted
        // (it draws its cube maps with it), which the others do not all have.
        self.scenes()
            .into_iter()
            .filter(|&(slot, _)| slot == 0)
            .map(|(slot, scene)| (scene, format!("scene {slot}"), gsys::env_sets(scene), gsys::active_env_set(scene)))
            .collect()
    }

    fn primitives_shown(&self) -> Option<bool> {
        Some(super::debug_draw::shown())
    }

    fn show_primitives(&self, on: bool) {
        super::debug_draw::show(on);
    }

    fn free_camera(&self) -> Option<bool> {
        agl_debug_camera::state()
    }

    fn set_free_camera(&self, on: bool) {
        crate::editor::game_thread::post(move || agl_debug_camera::set_state(on));
    }

    fn fly_camera(&self, flight: Option<Flight>) {
        use agl_debug_camera::{hold, ControlType, Held};
        crate::editor::game_thread::post(move || match flight {
            Some(Flight { turn, go, rise, faster }) => hold(ControlType::Fly, Held { turn, go, rise, away: faster }),
            None => hold(ControlType::Orbit, Held::default()),
        });
    }

    fn load_around_camera(&self, on: bool) {
        let owner = Self::base() + self.addrs.actor_system as u64;
        let eye = super::debug_draw::camera_position().filter(|_| on);
        crate::editor::game_thread::post(move || super::reference_position::set_extra(owner, eye));
    }

    fn add_entry(&self, from: u64, hash: u64, transform: Transform) {
        crate::editor::game_thread::post(move || super::placing::add(from, hash, &transform));
    }

    fn take_out_entry(&self, hash: u64) {
        crate::editor::game_thread::post(move || super::placing::take_out(hash));
    }

    fn put_back_entry(&self, hash: u64) {
        crate::editor::game_thread::post(move || super::placing::put_back(hash));
    }

    fn added_entry(&self, hash: u64) -> Option<u64> {
        super::placing::added(hash)
    }

    fn freeze(&self, on: bool) {
        let addrs = self.addrs.pause;
        if super::pause::want(on) {
            crate::editor::game_thread::post(move || super::pause::apply(addrs));
        }
    }

    fn drag_camera(&self, what: CameraDrag, by: [f32; 2]) {
        let what = match what {
            CameraDrag::Pan => agl_debug_camera::Drag::Pan,
            CameraDrag::Rotate => agl_debug_camera::Drag::Rotate,
            CameraDrag::Dolly => agl_debug_camera::Drag::Dolly,
        };
        crate::editor::game_thread::post(move || agl_debug_camera::drag(what, by));
    }

    fn apply_env_set(&self, scene: u64, index: u32) {
        let f = Self::base() as usize + self.addrs.apply_env_set;
        let env = scene + crate::profile::libs::gsys::SCENE_ENV;
        // flags bit 0: apply now; unit 0, the scene's own data set.
        let scene_slots = self.addrs.scene_slots;
        crate::editor::game_thread::post(move || {
            // The scene may have been replaced since the editor listed it (an area change): apply only to a live one.
            if Self::scenes_at(scene_slots).iter().any(|&(_, s)| s == scene) {
                unsafe { crate::guest::call(f, &[env, index as u64, 1, 0]) };
            }
        });
    }

    fn fields(&self, id: u64) -> Vec<Field> {
        if self.pre_actor_mgr().is_some_and(|m| is_entry(m, id)) {
            return pre_actor::read(id).map(pre_actor_fields).unwrap_or_default();
        }
        agl::obj_params(id).into_iter().filter_map(param_field).collect()
    }

    fn placed_actor(&self, id: u64) -> Option<PlacedActor> {
        self.pre_actor_mgr().filter(|&m| is_entry(m, id))?;
        let p = pre_actor::read(id)?;
        Some(PlacedActor { hash: p.hash, transform: p.transform, spawned: p.position.is_some() })
    }

    fn map_entry(&self, hash: u64) -> Option<MapEntry> {
        pre_actor::map_entry(Self::global(self.addrs.banc_module)?, hash)
    }

    fn set_transform(&self, id: u64, hash: u64, transform: Transform) {
        let mgr = self.addrs.pre_actor_mgr;
        crate::editor::game_thread::post(move || {
            // The map file may have been unloaded since: only the same entry.
            let ours = Self::global(mgr).is_some_and(|m| is_entry(m, id));
            if ours && pre_actor::read(id).is_some_and(|p| p.hash == hash) {
                pre_actor::set_transform(id, &transform);
                super::placing::moved(id, hash, &transform);
            }
        });
    }
}

/// Whether `id` is a PreActor of a loaded map file, or one added.
fn is_entry(mgr: u64, id: u64) -> bool {
    pre_actor::is_pre_actor(mgr, id) || super::placing::all().contains(&id)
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
