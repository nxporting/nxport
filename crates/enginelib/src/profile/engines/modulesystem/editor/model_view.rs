// A live actor's model as the editor shows it: each unit's bones (names, parents, local and world matrices) and materials
// (names, parameters), read and changed through the unit's own methods (its vtable slots: bone names, local matrices,
// material parameters). A pose on a bone is applied the way the game's own bone controllers apply theirs: the unit's bone
// callback is registered on its skeleton (callback bone, callback object), and when the skeleton calculates that bone's
// world matrix the callback replaces it. On the game's thread.

use std::sync::Mutex;

use crate::guest::memory::{read_cstr, read_f32, read_u32, read_u64, read_u8, readable_exec};
use crate::profile::given::Given;

/// Where a version's units keep what the views read: the vtable offsets of the methods, and the material table.
pub struct UnitAt {
    pub bone_count: u64,
    pub bone_name: u64,
    pub bone_parent: u64,
    pub bone_local: u64,
    pub bone_world: u64,
    /// The unit's skeleton, and in it the first bone to call the callback for (a u16, 0xffff for none) and the callback
    /// (the unit's own object at +callback_target, which calls the unit's callback object).
    pub skeleton: u64,
    pub skeleton_callback_bone: u64,
    pub skeleton_callback: u64,
    pub callback_target: u64,
    /// The unit's callback object (a delegate: vtable, then target, function), its default vtable (main + offset), the
    /// vtable method that says the callback is active (main + offset), and the flags the game sets with a callback: the
    /// unit's changed flag (u16 at +changed) and the callback flag (u16 at +callback_flags, bit 3).
    pub callback_object: u64,
    pub callback_default: usize,
    pub callback_active: usize,
    pub changed: u64,
    pub callback_flags: u64,
    pub material_count: u64,
    pub material_name: u64,
    pub material_param_name: u64,
    /// The pointer to a material parameter's value (the vector getters return it for every size).
    pub material_param: u64,
    /// The unit's setter of a material parameter that copies four floats (unit, material, parameter, values).
    pub set_material_param: u64,
    /// The materials: their table (+materials) and each entry's size. An entry's first member is its resource, whose
    /// +resource points at the pointer to the shader parameter resource: its dictionary of parameter names is at +params
    /// (count at +4), its descriptors (0x18 bytes) at +descriptors, where each has its value's offset at +0x10 and type at
    /// +param_type.
    pub materials: u64,
    pub material_size: u64,
    pub resource: u64,
    pub params: u64,
    pub descriptors: u64,
    pub param_type: u64,
}

pub static UNIT_AT: Given<UnitAt> = Given::new();

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    /// 3x4 by rows, and the scale.
    pub local: [f32; 12],
    pub scale: [f32; 3],
    pub world: [f32; 12],
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    /// The first four floats at the value.
    pub value: [f32; 4],
    /// How many of them the parameter has when it is a float vector (1 to 4); 0 for other types.
    pub floats: usize,
}

#[derive(Clone, Debug)]
pub struct Material {
    pub name: String,
    pub params: Vec<Param>,
}

#[derive(Clone, Debug)]
pub struct Unit {
    pub unit: u64,
    pub bones: Vec<Bone>,
    pub materials: Vec<Material>,
}

/// An actor's units as they were at the last frame it was wanted.
#[derive(Clone, Debug, Default)]
pub struct Model {
    pub actor: u64,
    pub units: Vec<Unit>,
}

/// The actors shown (the selected one and the gear it wears), each with the frame it was last asked for.
static WANTED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
static MODELS: Mutex<Vec<Model>> = Mutex::new(Vec::new());
static REFRESHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Frames a request stays alive.
const ALIVE: u64 = 8;

fn frames() -> u64 {
    crate::gpu::try_backend().map_or(0, |b| b.presented_frames())
}

fn alive(at: u64) -> bool {
    frames().saturating_sub(at) < ALIVE
}

/// Asks for the model of `actor` to be kept read (each frame, while asked for).
pub fn want(actor: u64) {
    let now = frames();
    {
        let mut wanted = WANTED.lock().unwrap();
        match wanted.iter_mut().find(|w| w.0 == actor) {
            Some(w) => w.1 = now,
            None => wanted.push((actor, now)),
        }
    }
    if !REFRESHING.swap(true, std::sync::atomic::Ordering::Relaxed) {
        crate::profile::game_thread::each_frame(refresh);
    }
}

/// The model last read, if it is `actor`'s.
pub fn model(actor: u64) -> Option<Model> {
    MODELS.lock().unwrap().iter().find(|m| m.actor == actor).cloned()
}

/// Whether bones are drawn.
pub fn drawing() -> bool {
    WANTED.lock().unwrap().iter().any(|w| alive(w.1))
}

fn refresh() {
    let actors: Vec<u64> = {
        let mut wanted = WANTED.lock().unwrap();
        wanted.retain(|w| alive(w.1));
        wanted.iter().map(|w| w.0).collect()
    };
    let mut models = Vec::new();
    for actor in actors {
        let read = read_model(actor);
        apply_poses(actor, &read);
        models.push(read);
    }
    *MODELS.lock().unwrap() = models;
}

fn read_model(actor: u64) -> Model {
    let units = super::drawn_object::actor_units(actor).into_iter().filter_map(read_unit).collect();
    Model { actor, units }
}

/// A method of the unit's: its vtable's slot.
fn slot(unit: u64, offset: u64) -> Option<usize> {
    let f = read_u64(read_u64(unit).filter(|&v| v != 0)? + offset).filter(|&f| readable_exec(f as usize))?;
    Some(f as usize)
}

fn matrix(at: u64) -> Option<[f32; 12]> {
    let mut m = [0.0; 12];
    for (i, v) in m.iter_mut().enumerate() {
        *v = read_f32(at + 4 * i as u64)?;
    }
    Some(m)
}

fn read_unit(unit: u64) -> Option<Unit> {
    let a = UNIT_AT.get()?;
    let call = |offset: u64, args: &[u64]| -> Option<u64> {
        let f = slot(unit, offset)?;
        // SAFETY: a live unit's own method, on the game's thread.
        Some(unsafe { crate::guest::call(f, args) })
    };
    let count = (call(a.bone_count, &[unit])? as u32).min(2048) as u64;
    let mut bones = Vec::new();
    for i in 0..count {
        let name_at = call(a.bone_name, &[unit, i])?;
        let name = read_cstr(name_at, 64).unwrap_or_default();
        let parent = call(a.bone_parent, &[unit, i])? as u16 as i16;
        let (mut local, mut scale, mut world) = ([0.0f32; 12], [0.0f32; 3], [0.0f32; 12]);
        call(a.bone_local, &[unit, local.as_mut_ptr() as u64, scale.as_mut_ptr() as u64, i])?;
        call(a.bone_world, &[unit, world.as_mut_ptr() as u64, i])?;
        bones.push(Bone { name, parent: usize::try_from(parent).ok(), local, scale, world });
    }
    let materials = read_materials(unit, a, &call);
    Some(Unit { unit, bones, materials })
}

fn read_materials(unit: u64, a: &UnitAt, call: &dyn Fn(u64, &[u64]) -> Option<u64>) -> Vec<Material> {
    let count = call(a.material_count, &[unit]).unwrap_or(0) as u16 as u64;
    (0..count.min(256))
        .filter_map(|m| {
            let name = read_cstr(call(a.material_name, &[unit, m])?, 96).unwrap_or_default();
            let entry = read_u64(unit + a.materials)? + m * a.material_size;
            let resource = read_u64(read_u64(read_u64(entry)? + a.resource)?)?;
            let table = read_u64(resource + a.params)?;
            let descriptors = read_u64(resource + a.descriptors)?;
            let n = read_u32(table + 4)?.min(256) as u64;
            let params = (0..n)
                .filter_map(|p| {
                    let name = read_cstr(call(a.material_param_name, &[unit, m, p])?, 96).unwrap_or_default();
                    let at = call(a.material_param, &[unit, m, p])?;
                    let value = std::array::from_fn(|k| read_f32(at + 4 * k as u64).unwrap_or(0.0));
                    let kind = read_u8(descriptors + p * 0x18 + a.param_type)?;
                    let floats = if (FLOAT..FLOAT + 4).contains(&kind) { (kind - FLOAT + 1) as usize } else { 0 };
                    Some(Param { name, value, floats })
                })
                .collect();
            Some(Material { name, params })
        })
        .collect()
}

/// The shader parameter type of a single float; float2 to float4 follow it.
const FLOAT: u8 = 12;

/// Sets a float vector parameter of a material of `unit` through the unit's own setter, which copies four floats and marks
/// the parameter changed: the floats after the parameter's own are given as they are.
pub fn set_param(actor: u64, unit: u64, material: u64, param: u64, floats: usize, value: [f32; 4]) {
    crate::profile::game_thread::post(move || {
        let Some(a) = UNIT_AT.get() else { return };
        let Some(f) = slot(unit, a.set_material_param) else { return };
        let Some(at) = slot(unit, a.material_param).and_then(|g| {
            // SAFETY: a live unit's own method, on the game's thread.
            Some(unsafe { crate::guest::call(g, &[unit, material, param]) })
        }) else {
            return;
        };
        let mut v: [f32; 4] = std::array::from_fn(|k| read_f32(at + 4 * k as u64).unwrap_or(0.0));
        v[..floats.min(4)].copy_from_slice(&value[..floats.min(4)]);
        // SAFETY: as above; the values live through the call.
        unsafe { crate::guest::call(f, &[unit, material, param, v.as_ptr() as u64]) };
        let _ = actor;
    });
}

/// A pose on a bone: the local matrix and scale it is given.
#[derive(Clone)]
struct Pose {
    actor: u64,
    unit: u64,
    bone: usize,
    local: [f32; 12],
    scale: [f32; 3],
}

static POSES: Mutex<Vec<Pose>> = Mutex::new(Vec::new());

/// The bone callback's function (a trampoline into `callback`), given at startup.
static CALLBACK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The vtable of the editor's callback object.
static OBJECT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

/// Gives the trampoline the skeleton's bone callback calls into.
pub fn give_callback(trampoline: usize) {
    CALLBACK.store(trampoline, std::sync::atomic::Ordering::Relaxed);
}

/// Poses the bone of `unit` of `actor` by its local matrix and scale, kept while the editor shows the actor.
pub fn pose(actor: u64, unit: u64, bone: usize, local: [f32; 12], scale: [f32; 3]) {
    {
        let mut poses = POSES.lock().unwrap();
        poses.retain(|p| !(p.actor == actor && p.unit == unit && p.bone == bone));
        poses.push(Pose { actor, unit, bone, local, scale });
    }
    crate::profile::game_thread::post(move || register(unit));
}

/// The values a posed bone holds (local matrix, scale), as the next edit starts from.
pub fn held(actor: u64, unit: u64, bone: usize) -> Option<([f32; 12], [f32; 3])> {
    POSES.lock().unwrap().iter().find(|p| p.actor == actor && p.unit == unit && p.bone == bone).map(|p| (p.local, p.scale))
}

/// Takes the pose off a bone: the game's animation has it again.
pub fn unpose(actor: u64, unit: u64, bone: usize) {
    POSES.lock().unwrap().retain(|p| !(p.actor == actor && p.unit == unit && p.bone == bone));
    crate::profile::game_thread::post(move || register(unit));
}

/// The bones of `actor` that are posed.
pub fn posed(actor: u64) -> Vec<(u64, usize)> {
    POSES.lock().unwrap().iter().filter(|p| p.actor == actor).map(|p| (p.unit, p.bone)).collect()
}

/// The vtable of the callback object: the callback, the default object's second method, and the one that says it is active.
fn object_vtable(a: &UnitAt) -> Option<usize> {
    let call = CALLBACK.load(std::sync::atomic::Ordering::Relaxed);
    if call == 0 {
        return None;
    }
    Some(*OBJECT.get_or_init(|| {
        let default = crate::profile::given::in_main(a.callback_default) as u64;
        let table = Box::leak(Box::new([call as u64, read_u64(default + 8).unwrap_or(0), crate::profile::given::in_main(a.callback_active)]));
        table.as_ptr() as usize
    }))
}

/// Registers the bone callback of `unit` for its posed bones, as the game's own bone controller does each frame: the
/// callback object, the skeleton's callback and first callback bone, and the changed flags. With no posed bones the
/// registration is taken off as the game does. A callback object that is not the default is the game's: left alone.
fn register(unit: u64) {
    let Some(a) = UNIT_AT.get() else { return };
    let Some(table) = object_vtable(a) else { return };
    let Some(skeleton) = read_u64(unit + a.skeleton) else { return };
    let current = read_u64(unit + a.callback_object).unwrap_or(0);
    let default = crate::profile::given::in_main(a.callback_default);
    let first = POSES.lock().unwrap().iter().filter(|p| p.unit == unit).map(|p| p.bone).min();
    let flags = (unit + a.callback_flags) as *mut u16;
    let changed = (unit + a.changed) as *mut u16;
    // SAFETY: a live unit and its skeleton, on the game's thread, as the game's own stores.
    unsafe {
        match first {
            Some(bone) if current == default || current == table as u64 => {
                *(( unit + a.callback_object) as *mut u64) = table as u64;
                *((skeleton + a.skeleton_callback) as *mut u64) = unit + a.callback_target;
                *((skeleton + a.skeleton_callback_bone) as *mut u16) = bone as u16;
                *flags |= 8;
                *changed |= 0x100;
            }
            None if current == table as u64 => {
                *((unit + a.callback_object) as *mut u64) = default;
                *((skeleton + a.skeleton_callback) as *mut u64) = 0;
                *((skeleton + a.skeleton_callback_bone) as *mut u16) = 0xffff;
                *flags &= !8;
            }
            _ => {}
        }
    }
}

/// The skeleton's bone callback, for a bone with a pose: the callback argument holds the bone index (which it sets to the
/// next bone it wants) and the bone's world matrix; the world matrix becomes the parent's times the pose.
pub unsafe extern "C" fn callback(this: u64, arg: u64) {
    let Some(a) = UNIT_AT.get() else { return };
    let unit = this - a.callback_object;
    let index = read_u32(arg).unwrap_or(0xffff) as usize;
    let Some(matrix) = read_u64(arg + 8) else { return };
    let (pose, next) = {
        let poses = POSES.lock().unwrap();
        let mine = poses.iter().filter(|p| p.unit == unit);
        (mine.clone().find(|p| p.bone == index).cloned(), mine.map(|p| p.bone).filter(|&b| b > index).min())
    };
    if let Some(next) = next {
        // SAFETY: the callback argument's bone index.
        *(arg as *mut u32) = next as u32;
    }
    let Some(pose) = pose else { return };
    *((unit + a.changed) as *mut u16) |= 0x100;
    let parent = read_unit_bone(unit, a, index).and_then(|b| b.parent);
    let world = match parent.and_then(|p| unit_world(unit, a, p)) {
        Some(p) => multiply(&p, &pose.local, pose.scale),
        None => {
            // A root: the game's world matrix is the unit's base (the actor's place) times the bone's local, so the base
            // is the incoming world with the unit's current local taken off, and the pose goes on in its place.
            let (mut l, mut sc) = ([0.0f32; 12], [1.0f32; 3]);
            let mut incoming = [0.0f32; 12];
            for (k, v) in incoming.iter_mut().enumerate() {
                *v = read_f32(matrix + 4 * k as u64).unwrap_or(0.0);
            }
            match slot(unit, a.bone_local) {
                Some(fl) => {
                    // SAFETY: a live unit's own method, on the game's thread.
                    crate::guest::call(fl, &[unit, l.as_mut_ptr() as u64, sc.as_mut_ptr() as u64, index as u64]);
                    let base = multiply(&incoming, &invert(&scale_columns(&l, sc)), [1.0; 3]);
                    multiply(&base, &pose.local, pose.scale)
                }
                None => incoming,
            }
        }
    };
    for (k, v) in world.iter().enumerate() {
        *((matrix + 4 * k as u64) as *mut f32) = *v;
    }
}

fn scale_columns(l: &[f32; 12], scale: [f32; 3]) -> [f32; 12] {
    std::array::from_fn(|i| if i % 4 < 3 { l[i] * scale[i % 4] } else { l[i] })
}

/// The inverse of a 3x4 by rows (affine).
fn invert(m: &[f32; 12]) -> [f32; 12] {
    let r = |i: usize, j: usize| m[i * 4 + j];
    let c = |i: usize, j: usize| r((i + 1) % 3, (j + 1) % 3) * r((i + 2) % 3, (j + 2) % 3) - r((i + 1) % 3, (j + 2) % 3) * r((i + 2) % 3, (j + 1) % 3);
    let det = r(0, 0) * c(0, 0) + r(0, 1) * c(0, 1) + r(0, 2) * c(0, 2);
    let d = if det.abs() > 1e-12 { 1.0 / det } else { 0.0 };
    let mut out = [0.0f32; 12];
    for i in 0..3 {
        for j in 0..3 {
            out[i * 4 + j] = c(j, i) * d;
        }
        out[i * 4 + 3] = -(0..3).map(|j| out[i * 4 + j] * r(j, 3)).sum::<f32>();
    }
    out
}

/// parent * (local with its columns scaled), 3x4 by rows.
fn multiply(p: &[f32; 12], l: &[f32; 12], scale: [f32; 3]) -> [f32; 12] {
    let mut r = [0.0f32; 12];
    for row in 0..3 {
        for col in 0..4 {
            let mut v = 0.0;
            for k in 0..3 {
                v += p[row * 4 + k] * l[k * 4 + col] * if col < 3 { scale[col] } else { 1.0 };
            }
            if col == 3 {
                v += p[row * 4 + 3];
            }
            r[row * 4 + col] = v;
        }
    }
    r
}

fn unit_world(unit: u64, a: &UnitAt, bone: usize) -> Option<[f32; 12]> {
    let f = slot(unit, a.bone_world)?;
    let mut world = [0.0f32; 12];
    // SAFETY: a live unit's own method, on the game's thread.
    unsafe { crate::guest::call(f, &[unit, world.as_mut_ptr() as u64, bone as u64]) };
    Some(world)
}

/// A bone's name-less record: its parent, read as the unit's own method gives it.
struct BoneParent {
    parent: Option<usize>,
}

fn read_unit_bone(unit: u64, a: &UnitAt, bone: usize) -> Option<BoneParent> {
    let f = slot(unit, a.bone_parent)?;
    // SAFETY: a live unit's own method, on the game's thread.
    let parent = unsafe { crate::guest::call(f, &[unit, bone as u64]) } as u16 as i16;
    Some(BoneParent { parent: usize::try_from(parent).ok() })
}

fn apply_poses(actor: u64, read: &Model) {
    let mut poses = POSES.lock().unwrap();
    // A pose of a unit the actor no longer has is dropped.
    poses.retain(|p| p.actor != actor || read.units.iter().any(|u| u.unit == p.unit));
    let mut units: Vec<u64> = poses.iter().filter(|p| p.actor == actor).map(|p| p.unit).collect();
    drop(poses);
    units.dedup();
    for unit in units {
        register(unit);
    }
}

/// The bones as lines in the world: each bone to its parent, and which is selected, for the debug drawer.
pub fn lines(selected: Option<(u64, usize)>) -> Vec<([f32; 3], [f32; 3], bool)> {
    let at = |b: &Bone| [b.world[3], b.world[7], b.world[11]];
    let mut lines = Vec::new();
    for u in MODELS.lock().unwrap().iter().flat_map(|m| &m.units) {
        for (i, b) in u.bones.iter().enumerate() {
            let Some(parent) = b.parent.and_then(|p| u.bones.get(p)) else { continue };
            lines.push((at(parent), at(b), selected == Some((u.unit, i))));
        }
    }
    lines
}

/// The bone the editor has selected, to draw.
static SELECTED: Mutex<Option<(u64, usize)>> = Mutex::new(None);

pub fn select(bone: Option<(u64, usize)>) {
    *SELECTED.lock().unwrap() = bone;
}

pub fn selected() -> Option<(u64, usize)> {
    *SELECTED.lock().unwrap()
}

/// The rotation of a 3x4 matrix as angles about x, y, z (radians; the matrix is Rz * Ry * Rx), and back.
pub fn euler(m: &[f32; 12]) -> [f32; 3] {
    let r = |row: usize, col: usize| m[row * 4 + col];
    let sy = -r(2, 0);
    let y = sy.clamp(-1.0, 1.0).asin();
    if sy.abs() < 0.99999 {
        [r(2, 1).atan2(r(2, 2)), y, r(1, 0).atan2(r(0, 0))]
    } else {
        [(-r(1, 2)).atan2(r(1, 1)), y, 0.0]
    }
}

pub fn from_euler(angles: [f32; 3], translation: [f32; 3]) -> [f32; 12] {
    let ([sx, sy, sz], [cx, cy, cz]) = (angles.map(f32::sin), angles.map(f32::cos));
    [
        cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx, translation[0],
        sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx, translation[1],
        -sy, cy * sx, cy * cx, translation[2],
    ]
}

