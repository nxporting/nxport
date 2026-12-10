// The objects ModuleSystem places from its map files, and the actors made from them. The game keeps one placed object
// per map entry of every loaded map file, with the entry's hash, transform and actor type; while the entry is spawned,
// the placed object points at its actor and the actor points back.

use crate::editor::{read_cstr, read_f32, read_u32, read_u64, readable};

/// The placement manager: its groups of placed objects (count, array), one per loaded map file.
const MGR_GROUP_COUNT: u64 = 0xa8;
const MGR_GROUPS: u64 = 0xb0;
/// A group: how many placed objects it has room for, and the objects.
const GROUP_STRIDE: u64 = 0x68;
const GROUP_CAPACITY: u64 = 0;
const GROUP_OBJECTS: u64 = 8;
/// A placed object.
const OBJECT_SIZE: u64 = 0x100;
const OBJECT_TYPE: u64 = 0x18;
const OBJECT_ACTOR: u64 = 0x20;
const OBJECT_POSITION: u64 = 0x40;
const OBJECT_SCALE: u64 = 0x70;
const OBJECT_HASH: u64 = 0x88;
/// The hash of an unused placed object.
const NO_HASH: u64 = u64::MAX;
/// An actor type's name.
const TYPE_NAME: u64 = 0x14;
/// An actor: where it is now, and its placed object.
const ACTOR_POSITION: u64 = 0x2b4;
const ACTOR_OBJECT: u64 = 0x370;

const PAGE: u64 = 0x4000;

/// A placed object whose actor exists.
pub struct Spawned {
    pub object: u64,
    pub type_name: String,
}

/// What the game holds about a placed object and its actor.
pub struct Placement {
    pub hash: u64,
    pub placed_position: [f32; 3],
    pub scale: [f32; 3],
    pub position: [f32; 3],
}

fn vec3(addr: u64) -> Option<[f32; 3]> {
    Some([read_f32(addr)?, read_f32(addr + 4)?, read_f32(addr + 8)?])
}

/// The groups' object arrays: (first object, room). `mgr` is the placement manager.
fn arrays(mgr: u64) -> Vec<(u64, u64)> {
    let (Some(count), Some(groups)) = (read_u32(mgr + MGR_GROUP_COUNT), read_u64(mgr + MGR_GROUPS)) else {
        return Vec::new();
    };
    (0..count.min(4096) as u64)
        .filter_map(|i| {
            let group = groups + i * GROUP_STRIDE;
            let room = read_u32(group + GROUP_CAPACITY)?.min(0x1_0000);
            let first = read_u64(group + GROUP_OBJECTS).filter(|&a| a != 0)?;
            Some((first, room as u64))
        })
        .collect()
}

/// The actor of a placed object, while it exists.
fn actor(object: u64) -> Option<u64> {
    let actor = read_u64(object + OBJECT_ACTOR).filter(|&a| a != 0)?;
    (read_u64(actor + ACTOR_OBJECT)? == object).then_some(actor)
}

/// The placed objects whose actors exist now, sorted by actor type.
pub fn spawned(mgr: u64) -> Vec<Spawned> {
    let mut out = Vec::new();
    for (first, room) in arrays(mgr) {
        let end = first + room * OBJECT_SIZE;
        let mut checked = first; // readable below here
        let mut object = first;
        while object < end {
            // Most entries are not spawned: check memory a page at a time, and read those directly.
            if object + OBJECT_SIZE > checked {
                let to = (object + PAGE).min(end);
                checked = if readable(object, to - object) { to } else { object + OBJECT_SIZE };
                if checked != to && !readable(object, OBJECT_SIZE) {
                    object += OBJECT_SIZE;
                    continue;
                }
            }
            // SAFETY: the check above covers the object.
            let (hash, has_actor) = unsafe {
                (*((object + OBJECT_HASH) as *const u64), *((object + OBJECT_ACTOR) as *const u64) != 0)
            };
            if hash != NO_HASH && has_actor && actor(object).is_some() {
                let type_name = read_u64(object + OBJECT_TYPE).and_then(|t| read_cstr(t + TYPE_NAME, 64));
                out.push(Spawned { object, type_name: type_name.unwrap_or_else(|| "?".into()) });
            }
            object += OBJECT_SIZE;
        }
    }
    out.sort_by(|a, b| a.type_name.cmp(&b.type_name));
    out
}

/// Whether `object` is one of the manager's placed objects.
pub fn is_object(mgr: u64, object: u64) -> bool {
    arrays(mgr)
        .into_iter()
        .any(|(first, room)| object >= first && object < first + room * OBJECT_SIZE && (object - first) % OBJECT_SIZE == 0)
}

/// A placed object's data; None once its actor is gone.
pub fn read(object: u64) -> Option<Placement> {
    let actor = actor(object)?;
    Some(Placement {
        hash: read_u64(object + OBJECT_HASH)?,
        placed_position: vec3(object + OBJECT_POSITION)?,
        scale: vec3(object + OBJECT_SCALE)?,
        position: vec3(actor + ACTOR_POSITION)?,
    })
}
