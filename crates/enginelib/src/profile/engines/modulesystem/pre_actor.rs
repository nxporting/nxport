// ModuleSystem's PreActors: one per entry of every loaded map file (Banc), with the entry's hash, transform and actor
// type. While the entry is spawned its PreActor points at the actor, and the actor points back; while it is not, or its actor
// sleeps far away, the game draws the PreActor in its place.

use crate::editor::backend::{rotation_angles, rotation_matrix, MapEntry, Transform};
use crate::editor::{read_cstr, read_u32, read_u64, readable, write_f32};

/// PreActorMgr: its groups of PreActors (count, array), one per loaded map file.
const MGR_GROUP_COUNT: u64 = 0xa8;
const MGR_GROUPS: u64 = 0xb0;
/// A group: how many PreActors it has room for, the PreActors, and how many it has.
const GROUP_STRIDE: u64 = 0x68;
const GROUP_CAPACITY: u64 = 0;
const GROUP_PRE_ACTORS: u64 = 8;
const GROUP_USED: u64 = 0x10;
/// A PreActor.
const PRE_ACTOR_SIZE: u64 = 0x100;
const PRE_ACTOR_TYPE: u64 = 0x18;
const PRE_ACTOR_ACTOR: u64 = 0x20;
const PRE_ACTOR_POSITION: u64 = 0x40;
const PRE_ACTOR_ROTATION: u64 = 0x4c; // a 3x3 matrix, by rows
const PRE_ACTOR_SCALE: u64 = 0x70;
const PRE_ACTOR_HASH: u64 = 0x88;
/// The hash of an unused PreActor.
const NO_HASH: u64 = u64::MAX;
/// An actor type's name.
const TYPE_NAME: u64 = 0x14;
/// An actor: where it is now, and its PreActor.
const ACTOR_POSITION: u64 = 0x2b4;
const ACTOR_PRE_ACTOR: u64 = 0x370;
/// The actor method that takes its PreActor's state again: (actor, its transform, its parameters).
const ACTOR_METHOD_REPLACE: u64 = 41;

/// BancModule, which loads the map files: its records of them (room, array).
const BANC_ROOM: u64 = 0x140;
const BANC_RECORDS: u64 = 0x148;
/// A map file's record: the file's path in the developers' tree, and the entries it placed, a ring of (hash, index).
const RECORD_STRIDE: u64 = 0x2e0;
const RECORD_PATH: u64 = 0x28;
const RECORD_TRANSFORM: u64 = 0x248; // a 3x4 matrix, by rows
const RECORD_RING: u64 = 0x298;
const RECORD_RING_ROOM: u64 = 0x2a0;
const RECORD_RING_START: u64 = 0x2a4;
const RECORD_RING_COUNT: u64 = 0x2a8;
const RING_STRIDE: u64 = 0x10;

const PAGE: u64 = 0x4000;

/// A PreActor whose actor exists.
pub struct Spawned {
    pub pre_actor: u64,
    pub hash: u64,
    pub type_name: String,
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
    let (Some(count), Some(groups)) = (read_u32(mgr + MGR_GROUP_COUNT), read_u64(mgr + MGR_GROUPS)) else {
        return Vec::new();
    };
    (0..count.min(4096) as u64)
        .filter_map(|i| {
            let group = groups + i * GROUP_STRIDE;
            let room = read_u32(group + GROUP_CAPACITY)?.min(0x10_0000);
            let first = read_u64(group + GROUP_PRE_ACTORS).filter(|&a| a != 0)?;
            Some((first, room as u64))
        })
        .collect()
}

/// The actor of a PreActor, while it exists.
pub fn actor(pre_actor: u64) -> Option<u64> {
    let actor = read_u64(pre_actor + PRE_ACTOR_ACTOR).filter(|&a| a != 0)?;
    (read_u64(actor + ACTOR_PRE_ACTOR)? == pre_actor).then_some(actor)
}

/// The PreActors whose actors exist now, sorted by actor type.
pub fn spawned(mgr: u64) -> Vec<Spawned> {
    let mut out = Vec::new();
    for (first, room) in arrays(mgr) {
        let end = first + room * PRE_ACTOR_SIZE;
        let mut checked = first; // readable below here
        let mut pre_actor = first;
        while pre_actor < end {
            // Most entries are not spawned: check memory a page at a time, and read those directly.
            if pre_actor + PRE_ACTOR_SIZE > checked {
                let to = (pre_actor + PAGE).min(end);
                checked = if readable(pre_actor, to - pre_actor) { to } else { pre_actor + PRE_ACTOR_SIZE };
                if checked != to && !readable(pre_actor, PRE_ACTOR_SIZE) {
                    pre_actor += PRE_ACTOR_SIZE;
                    continue;
                }
            }
            // SAFETY: the check above covers the pre_actor.
            let (hash, has_actor) = unsafe {
                (*((pre_actor + PRE_ACTOR_HASH) as *const u64), *((pre_actor + PRE_ACTOR_ACTOR) as *const u64) != 0)
            };
            if hash != NO_HASH && has_actor && actor(pre_actor).is_some() {
                let type_name = read_u64(pre_actor + PRE_ACTOR_TYPE).and_then(|t| read_cstr(t + TYPE_NAME, 64));
                out.push(Spawned { pre_actor, hash, type_name: type_name.unwrap_or_else(|| "?".into()) });
            }
            pre_actor += PRE_ACTOR_SIZE;
        }
    }
    out.sort_by(|a, b| a.type_name.cmp(&b.type_name));
    out
}

/// One PreActor and its actor type's name.
pub fn spawned_one(pre_actor: u64) -> Option<Spawned> {
    let hash = read_u64(pre_actor + PRE_ACTOR_HASH).filter(|&h| h != NO_HASH)?;
    let type_name = read_u64(pre_actor + PRE_ACTOR_TYPE).and_then(|t| read_cstr(t + TYPE_NAME, 64))?;
    Some(Spawned { pre_actor, hash, type_name })
}

/// What tells the map files loaded now from others: of each group, where its PreActors are, how many it has, and the first
/// one's hash (the game uses a group's room again for another map file).
pub fn groups(mgr: u64) -> Vec<(u64, u32, u64)> {
    let count = read_u32(mgr + MGR_GROUP_COUNT).unwrap_or(0).min(4096) as u64;
    let Some(groups) = read_u64(mgr + MGR_GROUPS) else { return Vec::new() };
    (0..count)
        .filter_map(|i| {
            let group = groups + i * GROUP_STRIDE;
            let first = read_u64(group + GROUP_PRE_ACTORS).filter(|&a| a != 0)?;
            Some((first, read_u32(group + GROUP_USED)?, read_u64(first + PRE_ACTOR_HASH).unwrap_or(NO_HASH)))
        })
        .collect()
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

/// The PreActors (and their hashes) of those of the entries `hashes` that are in the loaded map files.
pub fn find_all(mgr: u64, hashes: &[u64]) -> Vec<(u64, u64)> {
    let mut found = Vec::new();
    walk(mgr, |pre_actor, h| {
        if hashes.contains(&h) {
            found.push((pre_actor, h));
        }
        false
    });
    found
}

/// Goes through the PreActors of the loaded map files with their hashes, until `stop`.
fn walk(mgr: u64, mut stop: impl FnMut(u64, u64) -> bool) {
    for (first, room) in arrays(mgr) {
        let end = first + room * PRE_ACTOR_SIZE;
        let mut from = first;
        while from < end {
            let to = (from + PAGE).min(end);
            if readable(from, to - from) {
                for p in (from..to).step_by(PRE_ACTOR_SIZE as usize) {
                    // SAFETY: the check above covers the whole page's worth.
                    let hash = unsafe { *((p + PRE_ACTOR_HASH) as *const u64) };
                    if hash != NO_HASH && stop(p, hash) {
                        return;
                    }
                }
            }
            from = to;
        }
    }
}

/// Whether `pre_actor` is one of the manager's PreActors.
pub fn is_pre_actor(mgr: u64, pre_actor: u64) -> bool {
    arrays(mgr)
        .into_iter()
        .any(|(first, room)| pre_actor >= first && pre_actor < first + room * PRE_ACTOR_SIZE && (pre_actor - first) % PRE_ACTOR_SIZE == 0)
}

/// Where a spawned PreActor is placed: position, rotation (3x3, by rows) and scale. None once it is not spawned or its
/// place has gone to an entry with another hash.
pub fn placement(pre_actor: u64, hash: u64) -> Option<([f32; 3], [f32; 9], [f32; 3])> {
    if read_u64(pre_actor + PRE_ACTOR_HASH)? != hash {
        return None;
    }
    actor(pre_actor)?;
    Some((vec3(pre_actor + PRE_ACTOR_POSITION)?, floats(pre_actor + PRE_ACTOR_ROTATION)?, vec3(pre_actor + PRE_ACTOR_SCALE)?))
}

/// A PreActor's data; None if it is unused.
pub fn read(pre_actor: u64) -> Option<PreActor> {
    Some(PreActor {
        hash: read_u64(pre_actor + PRE_ACTOR_HASH).filter(|&h| h != NO_HASH)?,
        transform: Transform {
            position: vec3(pre_actor + PRE_ACTOR_POSITION)?,
            rotation: rotation_angles(floats(pre_actor + PRE_ACTOR_ROTATION)?),
            scale: vec3(pre_actor + PRE_ACTOR_SCALE)?,
        },
        position: actor(pre_actor).and_then(|a| vec3(a + ACTOR_POSITION)),
    })
}

/// Places a PreActor somewhere else, its actor with it if that exists. On the game's main thread.
pub fn set_transform(pre_actor: u64, t: &Transform) {
    let m = rotation_matrix(t.rotation);
    let parts = [(PRE_ACTOR_POSITION, &t.position[..]), (PRE_ACTOR_ROTATION, &m[..]), (PRE_ACTOR_SCALE, &t.scale[..])];
    for (at, values) in parts {
        for (i, &v) in values.iter().enumerate() {
            if !write_f32(pre_actor + at + i as u64 * 4, v) {
                return;
            }
        }
    }
    let Some(actor) = actor(pre_actor) else { return super::stand_in::place(pre_actor) };
    let method = read_u64(actor).and_then(|vtable| read_u64(vtable + ACTOR_METHOD_REPLACE * 8));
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
    let room = read_u32(banc + BANC_ROOM)?.min(4096) as u64;
    let records = read_u64(banc + BANC_RECORDS)?;
    let record = (0..room).map(|i| records + i * RECORD_STRIDE).find(|&r| has_entry(r, hash).unwrap_or(false))?;
    let path = read_cstr(read_u64(record + RECORD_PATH)?, 256)?;
    let name = path.strip_prefix("Work/Banc/Scene/")?.strip_suffix(".json")?;
    Some(MapEntry { file: format!("Banc/{name}.byml"), placed: floats(record + RECORD_TRANSFORM)? })
}

fn has_entry(record: u64, hash: u64) -> Option<bool> {
    let (room, count) = (read_u32(record + RECORD_RING_ROOM)? as u64, read_u32(record + RECORD_RING_COUNT)? as u64);
    let (ring, start) = (read_u64(record + RECORD_RING)?, read_u32(record + RECORD_RING_START)? as u64);
    if count == 0 || count > room || start >= room || room > 0x1_0000 {
        return Some(false);
    }
    let whole = readable(ring, room * RING_STRIDE);
    Some((0..count).any(|i| {
        let at = ring + (start + i) % room * RING_STRIDE;
        // SAFETY: read directly only when the whole ring was checked.
        if whole { unsafe { *(at as *const u64) == hash } } else { read_u64(at) == Some(hash) }
    }))
}
