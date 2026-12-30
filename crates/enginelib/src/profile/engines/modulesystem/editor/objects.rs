// What the editor works with: the running game's editable objects and their fields, where things are placed, how the
// game's picture is seen, and what flies the free camera. 

use std::sync::{Arc, Mutex};

use crate::profile::engines::modulesystem::engine::banc::live_edits;
use crate::profile::engines::modulesystem::engine::banc::placement_mgr::PlacementMgr;
use crate::profile::engines::modulesystem::engine::banc::pre_actor::{PreActor, Snapshot};
use crate::profile::engines::modulesystem::engine::component::component_view;
use crate::profile::libs::agl::utl::parameter::{self, ParamValue};
use crate::profile::libs::gsys::model_scene::SceneSlots;
use crate::profile::libs::sead::transform::Transform;

/// A live editable object the game exposes (a model unit, a parameter object, a placed actor, …).
pub struct EditorObject {
    /// A stable handle the editor can resolve back to the live object (e.g. a guest address).
    pub id: u64,
    /// What kind of object it is ("ModelUnit", "ParameterObj", "Actor", …).
    pub kind: &'static str,
    /// A human-readable name (an actor's Gyaml, a node name, …).
    pub label: String,
    /// The folders the object sits in, outermost first (the game's own grouping, where it has one).
    pub path: Vec<Folder>,
    /// The icon the game's editor showed for the object, by the game's icon name ("CIRCLE_RED", …).
    pub icon: Option<String>,
    /// The object it is shown under (its id), where a component links the two (worn, bound to, ...).
    pub under: Option<u64>,
}

/// A folder of the object tree, with the icon the game's editor showed for it ("FOLDER_BLUE", …).
#[derive(Clone, PartialEq)]
pub struct Folder {
    pub name: String,
    pub icon: Option<String>,
    /// What the player knows it as, where that is something else.
    pub known_as: Option<String>,
}

/// One field of an object.
pub struct Field {
    pub name: String,
    /// The parameter's name hash, where the field is an agl parameter (it is written through it).
    pub hash: Option<u32>,
    /// What the game's editor called the field, where known.
    pub label: Option<String>,
    /// The range the game's editor gave its slider.
    pub range: Option<(f32, f32)>,
    pub value: FieldValue,
}

#[allow(dead_code)]
#[derive(Debug)]
pub enum FieldValue {
    Bool(bool),
    Int(i64),
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    /// Red, green, blue and alpha.
    Color([f32; 4]),
    Text(String),
    /// A value of another type, shown as text.
    Opaque(String),
}

/// An entry of a loaded map file: its hash, where it is placed, and whether its actor exists now.
pub struct PlacedActor {
    pub hash: u64,
    pub transform: Transform,
    pub spawned: bool,
}

struct Listed {
    objects: Arc<Vec<EditorObject>>,
    /// The registry's change count they were listed at.
    at: Option<u64>,
    /// The game has been asked for them.
    asked: bool,
}

static LISTED: Mutex<Option<Listed>> = Mutex::new(None);

/// The live objects, listed again when the game has made or freed an actor since. The game lists them, on its thread.
pub fn live_objects() -> Arc<Vec<EditorObject>> {
    use crate::profile::engines::modulesystem::engine::actor::actor_mgr;
    let Ok(mut listed) = LISTED.lock() else { return Arc::default() };
    let l = listed.get_or_insert_with(|| Listed { objects: Arc::default(), at: None, asked: false });
    let now = actor_mgr::changes();
    if !l.asked && l.at != Some(now) {
        l.asked = true;
        crate::profile::game_thread::post(move || {
            let objects = Arc::new(list());
            if let Ok(mut listed) = LISTED.lock() {
                *listed = Some(Listed { objects, at: Some(now), asked: false });
            }
        });
    }
    l.objects.clone()
}

/// What a click in the game's picture found: an entry of a map file, or an actor the game spawned at run time (no entry;
/// shown, not edited).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Picked {
    Entry(u64),
    Runtime(u64),
}

/// Lists the live objects. On the game's main thread.
fn list() -> Vec<EditorObject> {
    let mut out = Vec::new();
    for (slot, scene) in SceneSlots::instance().map(|s| s.scenes()).unwrap_or_default() {
        let scene_folder = Folder { name: format!("scene {slot}"), icon: None, known_as: None };
        for folder in scene.env_obj_mgr().map(|m| m.tree()).unwrap_or_default() {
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
        let known_as = super::KNOWN_AS.get().and_then(|known_as| known_as(&s.type_name));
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

/// The fields of the object `id`.
pub fn fields(id: u64) -> Vec<Field> {
    if PlacementMgr::instance().is_some() && live_edits::is_entry(PreActor(id)) {
        return PreActor(id).read().map(pre_actor_fields).unwrap_or_default();
    }
    parameter::ParameterObj(id).params().into_iter().filter_map(param_field).collect()
}

/// Writes a parameter of the object `id` (an agl ParameterObj: an env object's, ...) found by its name hash, on the
/// game's thread, where the game reads it: the running game uses the value from its next read on.
pub fn set_param(id: u64, hash: u32, value: ParamValue) {
    let scenes = SceneSlots::instance().map(|s| s.scenes()).unwrap_or_default();
    crate::profile::game_thread::post(move || {
        // An env object takes its values from its manager's env-set archive whenever the set is applied: the value
        // goes there, and the set is applied again. Else (another kind of object) into the object itself.
        let obj = parameter::ParameterObj(id);
        let name = obj.params().into_iter().find(|p| p.name_hash() == Some(crate::profile::libs::sead::hash_crc32::calc_hash(b"name")));
        if let Some(ParamValue::Text(name)) = name.and_then(|p| p.value()).filter(|v| matches!(v, ParamValue::Text(t) if !t.is_empty())) {
            for (_, scene) in &scenes {
                let Some(mgr) = scene.env_obj_mgr() else { continue };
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

/// The entry of a loaded map file (or one added) that is the object `id`.
pub fn placed_actor(id: u64) -> Option<PlacedActor> {
    live_edits::is_entry(PreActor(id)).then_some(())?;
    let p = PreActor(id).read()?;
    Some(PlacedActor { hash: p.hash, transform: p.transform, spawned: p.position.is_some() })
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
