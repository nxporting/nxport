// ModuleSystem's PreActors: one per entry of every loaded map file (Banc), with the entry's hash, transform and actor
// type. While the entry is spawned its PreActor points at the actor, and the actor points back; while it is not, or its actor
// sleeps far away, the game draws the PreActor in its place.

use crate::editor::backend::{rotation_angles, rotation_matrix, MapEntry, Transform};
use crate::editor::{read_cstr, read_u32, read_u64, readable, write_f32};

/// The hash of an unused PreActor.
const NO_HASH: u64 = u64::MAX;

/// Where a version of the game keeps what this reads: its PreActorMgr, PreActors, actors and BancModule (offsets), and the
/// actor method that takes its PreActor's state again (vtable index). Given by the game's profile.
pub struct Layout {
    /// PreActorMgr: its groups of PreActors (count, array), one per loaded map file.
    pub mgr_group_count: u64,
    pub mgr_groups: u64,
    /// A group: how many PreActors it has room for, the PreActors, and how many it has.
    pub group_stride: u64,
    pub group_capacity: u64,
    pub group_pre_actors: u64,
    pub group_used: u64,
    /// A PreActor.
    pub pre_actor_size: u64,
    pub pre_actor_type: u64,
    pub pre_actor_actor: u64,
    pub pre_actor_position: u64,
    /// Its rotation, a 3x3 matrix by rows.
    pub pre_actor_rotation: u64,
    pub pre_actor_scale: u64,
    pub pre_actor_hash: u64,
    /// An actor type's name.
    pub type_name: u64,
    /// An actor: where it is now, and its PreActor.
    pub actor_position: u64,
    pub actor_pre_actor: u64,
    /// The actor method that takes its PreActor's state again: (actor, its transform, its parameters).
    pub actor_method_replace: u64,
    /// BancModule, which loads the map files: its records of them (room, array).
    pub banc_room: u64,
    pub banc_records: u64,
    /// A map file's record: the file's path in the developers' tree, and the entries it placed, a ring of (hash, index).
    pub record_stride: u64,
    pub record_path: u64,
    /// Its transform, a 3x4 matrix by rows.
    pub record_transform: u64,
    pub record_ring: u64,
    pub record_ring_room: u64,
    pub record_ring_start: u64,
    pub record_ring_count: u64,
    pub ring_stride: u64,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn install(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The layout given; asked for only by what the profile set up after giving it.
fn l() -> &'static Layout {
    LAYOUT.get().expect("pre_actor: no layout given")
}

/// A PreActor, its actor type's name, and where it is (its actor, while that exists).
pub struct Spawned {
    pub pre_actor: u64,
    pub hash: u64,
    pub type_name: String,
    pub position: [f32; 3],
}

/// What the game holds about a PreActor and its actor.
pub struct PreActor {
    pub hash: u64,
    /// Where it is placed.
    pub transform: Transform,
    /// Where its actor is, while that exists.
    pub position: Option<[f32; 3]>,
}

fn vec3(addr: u64) -> Option<[f32; 3]> {
    floats(addr)
}

/// The groups' pre_actor arrays: (first pre_actor, room). `mgr` is PreActorMgr.
fn arrays(mgr: u64) -> Vec<(u64, u64)> {
    let (Some(count), Some(groups)) = (read_u32(mgr + l().mgr_group_count), read_u64(mgr + l().mgr_groups)) else {
        return Vec::new();
    };
    (0..count.min(4096) as u64)
        .filter_map(|i| {
            let group = groups + i * l().group_stride;
            let room = read_u32(group + l().group_capacity)?.min(0x10_0000);
            let first = read_u64(group + l().group_pre_actors).filter(|&a| a != 0)?;
            Some((first, room as u64))
        })
        .collect()
}

/// The actor of a PreActor, while it exists.
pub fn actor(pre_actor: u64) -> Option<u64> {
    let actor = read_u64(pre_actor + l().pre_actor_actor).filter(|&a| a != 0)?;
    (read_u64(actor + l().actor_pre_actor)? == pre_actor).then_some(actor)
}

/// Whether a PreActor's actor is one: what it was is marked by the lowest bits once it has gone for good.
fn is_pointer(actor: u64) -> bool {
    actor != 0 && actor & 7 == 0
}

/// An actor type's name.
/// # Safety
/// `of_type` is one, or null.
unsafe fn type_name(of_type: u64) -> String {
    if of_type == 0 {
        return "?".into();
    }
    std::ffi::CStr::from_ptr((of_type + l().type_name) as *const std::ffi::c_char).to_string_lossy().into_owned()
}

/// The PreActors whose actors exist now, sorted by actor type.
pub fn spawned(mgr: u64) -> Vec<Spawned> {
    listed(mgr, None)
}

/// The PreActors whose actors exist now and, with `near` (a position and a distance), all others there (the bodies of
/// houses: the game draws those without an actor), sorted by actor type. On the game's thread, where none of them goes
/// meanwhile.
pub fn listed(mgr: u64, near: Option<([f32; 3], f32)>) -> Vec<Spawned> {
    let mut out = Vec::new();
    walk(mgr, |pre_actor, hash| {
        // SAFETY: a PreActor in use, whose type is for good, and its actor.
        unsafe {
            let at = *((pre_actor + l().pre_actor_position) as *const [f32; 3]);
            let actor = *((pre_actor + l().pre_actor_actor) as *const u64);
            let lives = is_pointer(actor) && *((actor + l().actor_pre_actor) as *const u64) == pre_actor;
            let here = || near.is_some_and(|(p, far)| (0..3).map(|i| (p[i] - at[i]).powi(2)).sum::<f32>() <= far * far);
            if lives || here() {
                let position = if lives { *((actor + l().actor_position) as *const [f32; 3]) } else { at };
                let of_type = *((pre_actor + l().pre_actor_type) as *const u64);
                out.push(Spawned { pre_actor, hash, type_name: type_name(of_type), position });
            }
        }
        false
    });
    out.sort_by(|a, b| a.type_name.cmp(&b.type_name));
    out
}

/// One PreActor and its actor type's name.
pub fn spawned_one(pre_actor: u64) -> Option<Spawned> {
    let hash = read_u64(pre_actor + l().pre_actor_hash).filter(|&h| h != NO_HASH)?;
    let type_name = read_u64(pre_actor + l().pre_actor_type).and_then(|t| read_cstr(t + l().type_name, 64))?;
    let p = read(pre_actor)?;
    Some(Spawned { pre_actor, hash, type_name, position: p.position.unwrap_or(p.transform.position) })
}

/// The PreActor of the entry `hash` of a loaded map file.
pub fn find(mgr: u64, hash: u64) -> Option<u64> {
    let mut found = None;
    walk(mgr, |pre_actor, h| {
        if h == hash {
            found = Some(pre_actor);
        }
        found.is_some()
    });
    found
}

/// Goes through the PreActors of the loaded map files with their hashes, until `stop`. On the game's thread.
fn walk(mgr: u64, mut stop: impl FnMut(u64, u64) -> bool) {
    for (first, room) in arrays(mgr) {
        if !readable(first, room * l().pre_actor_size) {
            continue;
        }
        for pre_actor in (first..first + room * l().pre_actor_size).step_by(l().pre_actor_size as usize) {
            // SAFETY: the check above covers it.
            let hash = unsafe { *((pre_actor + l().pre_actor_hash) as *const u64) };
            if hash != NO_HASH && stop(pre_actor, hash) {
                return;
            }
        }
    }
}

/// Whether `pre_actor` is one of the manager's PreActors.
pub fn is_pre_actor(mgr: u64, pre_actor: u64) -> bool {
    arrays(mgr)
        .into_iter()
        .any(|(first, room)| pre_actor >= first && pre_actor < first + room * l().pre_actor_size && (pre_actor - first) % l().pre_actor_size == 0)
}

/// Where a spawned PreActor is placed: position, rotation (3x3, by rows) and scale. None once it is not spawned or its
/// place has gone to an entry with another hash.
pub fn placement(pre_actor: u64, hash: u64) -> Option<([f32; 3], [f32; 9], [f32; 3])> {
    if read_u64(pre_actor + l().pre_actor_hash)? != hash {
        return None;
    }
    actor(pre_actor)?;
    Some((vec3(pre_actor + l().pre_actor_position)?, floats(pre_actor + l().pre_actor_rotation)?, vec3(pre_actor + l().pre_actor_scale)?))
}

/// A PreActor's data; None if it is unused.
pub fn read(pre_actor: u64) -> Option<PreActor> {
    Some(PreActor {
        hash: read_u64(pre_actor + l().pre_actor_hash).filter(|&h| h != NO_HASH)?,
        transform: Transform {
            position: vec3(pre_actor + l().pre_actor_position)?,
            rotation: rotation_angles(floats(pre_actor + l().pre_actor_rotation)?),
            scale: vec3(pre_actor + l().pre_actor_scale)?,
        },
        position: actor(pre_actor).and_then(|a| vec3(a + l().actor_position)),
    })
}

/// Places a PreActor somewhere else, its actor with it if that exists. On the game's main thread.
pub fn set_transform(pre_actor: u64, t: &Transform) {
    let m = rotation_matrix(t.rotation);
    let parts = [(l().pre_actor_position, &t.position[..]), (l().pre_actor_rotation, &m[..]), (l().pre_actor_scale, &t.scale[..])];
    for (at, values) in parts {
        for (i, &v) in values.iter().enumerate() {
            if !write_f32(pre_actor + at + i as u64 * 4, v) {
                return;
            }
        }
    }
    let Some(actor) = actor(pre_actor) else { return super::stand_in::place(pre_actor) };
    let method = read_u64(actor).and_then(|vtable| read_u64(vtable + l().actor_method_replace * 8));
    let Some(method) = method.filter(|&m| crate::editor::readable_exec(m as usize)) else { return };
    // Both its transform and its parameters: with the transform alone, some actors stop updating (the game leaves them out
    // of its per-frame work) and their model and collision stay behind.
    // SAFETY: a live actor's own method, on the thread that runs actors.
    unsafe { crate::guest::call(method as usize, &[actor, 1, 1]) };
}

fn floats<const N: usize>(addr: u64) -> Option<[f32; N]> {
    // SAFETY: the whole range is checked.
    readable(addr, N as u64 * 4).then(|| unsafe { (addr as *const [f32; N]).read_unaligned() })
}

/// The loaded map file that has the entry `hash`. `banc` is BancModule.
pub fn map_entry(banc: u64, hash: u64) -> Option<MapEntry> {
    let room = read_u32(banc + l().banc_room)?.min(4096) as u64;
    let records = read_u64(banc + l().banc_records)?;
    let record = (0..room).map(|i| records + i * l().record_stride).find(|&r| has_entry(r, hash).unwrap_or(false))?;
    let path = read_cstr(read_u64(record + l().record_path)?, 256)?;
    let name = path.strip_prefix("Work/Banc/Scene/")?.strip_suffix(".json")?;
    Some(MapEntry { file: format!("Banc/{name}.byml"), placed: floats(record + l().record_transform)? })
}

fn has_entry(record: u64, hash: u64) -> Option<bool> {
    let (room, count) = (read_u32(record + l().record_ring_room)? as u64, read_u32(record + l().record_ring_count)? as u64);
    let (ring, start) = (read_u64(record + l().record_ring)?, read_u32(record + l().record_ring_start)? as u64);
    if count == 0 || count > room || start >= room || room > 0x1_0000 {
        return Some(false);
    }
    let whole = readable(ring, room * l().ring_stride);
    Some((0..count).any(|i| {
        let at = ring + (start + i) % room * l().ring_stride;
        // SAFETY: read directly only when the whole ring was checked.
        if whole { unsafe { *(at as *const u64) == hash } } else { read_u64(at) == Some(hash) }
    }))
}
