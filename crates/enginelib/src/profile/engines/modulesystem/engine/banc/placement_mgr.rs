// PlacementMgr: the PreActors of the loaded map files, in one group per file, and the functions with which the game adds a
// PreActor, makes its actor, and takes it out of the world and shows it again. The binary does not show its namespace.

use crate::guest::memory::{load, read_u32, read_u64};
use std::collections::HashMap;

use crate::profile::given::{in_main, Given};

use super::pre_actor::{PreActor, AT as PRE_ACTOR, PLACEMENT_AT};

/// Where a PlacementMgr's groups' PreActors are: their arrays (first PreActor, room) and a PreActor's size.
pub struct Slots {
    groups: Vec<(u64, u64)>,
    size: u64,
}

impl Slots {
    /// Each of them.
    pub fn pre_actors(&self) -> impl Iterator<Item = u64> + '_ {
        let size = self.size.max(1);
        self.groups.iter().flat_map(move |&(first, room)| (0..room).map(move |k| first + k * size)).filter(move |_| self.size > 0)
    }

    /// Whether `p` is one of them.
    pub fn holds(&self, p: u64) -> bool {
        self.size > 0
            && self.groups.iter().any(|&(first, room)| p >= first && p < first + room * self.size && (p - first) % self.size == 0)
    }
}

/// The loaded map files' PreActors as one walk found them: by their entries' hashes, and those with a static compound entry.
struct Index {
    groups: Vec<(u64, u64)>,
    placed: Option<u64>,
    by_hash: HashMap<u64, u64>,
    with_compound: Vec<u64>,
}

static INDEX: std::sync::Mutex<Option<Index>> = std::sync::Mutex::new(None);

/// The game's PlacementMgr.
#[derive(Clone, Copy)]
pub struct PlacementMgr(pub u64);

/// What it asks for an actor with.
const REQUEST: [u64; 6] = [0, 0, 0, 0, 0, 1];

impl PlacementMgr {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        read_u64(in_main(at.instance)).filter(|&m| m != 0).map(Self)
    }

    // Members.

    /// Its groups' PreActor arrays: (first PreActor, room).
    fn groups(&self) -> Vec<(u64, u64)> {
        let Some(at) = AT.get() else { return Vec::new() };
        at.group_tables.iter().flat_map(|&(count, groups)| self.groups_of(at, count, groups)).collect()
    }

    fn groups_of(&self, at: &At, count: u64, groups: u64) -> Vec<(u64, u64)> {
        let (Some(count), Some(groups)) = (read_u32(self.0 + count), read_u64(self.0 + groups)) else { return Vec::new() };
        let count = count.min(4096) as u64;
        // The table is the game's, live while it holds the groups: checked once, then read as the game reads it.
        let whole = crate::guest::memory::readable(groups, count * at.group_stride);
        (0..count)
            .filter_map(|i| {
                let group = groups + i * at.group_stride;
                let (room, first) = if whole {
                    // SAFETY: inside the table checked above.
                    unsafe { (load::<u32>(group + at.group_capacity), load::<u64>(group + at.group_pre_actors)) }
                } else {
                    (read_u32(group + at.group_capacity)?, read_u64(group + at.group_pre_actors)?)
                };
                Some((first.ne(&0).then_some(first)?, room.min(0x10_0000) as u64))
            })
            .collect()
    }

    /// Goes through the PreActors of the loaded map files that are in use, until `stop`. On the game's thread.
    pub fn each(&self, mut stop: impl FnMut(PreActor, u64) -> bool) {
        self.walk(&self.groups(), |p, hash, _| stop(p, hash));
    }

    /// The same over `groups`, saying whether each PreActor's array was found readable whole (then it is read as the game
    /// reads it, without a check per read).
    fn walk(&self, groups: &[(u64, u64)], mut stop: impl FnMut(PreActor, u64, bool) -> bool) {
        let Some(size) = PRE_ACTOR.get().map(|p| p.size).filter(|&s| s > 0) else { return };
        for &(first, room) in groups {
            let whole = crate::guest::memory::readable(first, room * size);
            for p in (first..first + room * size).step_by(size as usize).map(PreActor) {
                // SAFETY: a PreActor of the array checked above, on the game's thread.
                let hash = if whole { unsafe { p.hash_in_array() } } else { p.hash() };
                if let Some(hash) = hash {
                    if stop(p, hash, whole) {
                        return;
                    }
                }
            }
        }
    }

    // Added methods.

    /// The PreActor of the map entry whose static collision has instance `id` of `shape`. On the game's thread. The one
    /// found last for an instance is asked first; else the PreActors that have a static compound entry are asked, from the
    /// index of the loaded map files.
    pub fn of_static_collision(&self, shape: crate::profile::libs::hknp::compound_shape::HknpCompoundShape, id: u16) -> Option<PreActor> {
        use crate::profile::libs::phive::static_compound::StaticCompoundSet;
        static KNOWN: std::sync::Mutex<Vec<(u64, u16, u64)>> = std::sync::Mutex::new(Vec::new());
        let has = |p: PreActor| {
            let Some((set, entry)) = p.static_compound().and_then(StaticCompoundSet::of) else { return false };
            set.entry_instances(entry).iter().any(|&(s, i)| s == shape && i == id)
        };
        let known = KNOWN.lock().unwrap().iter().find(|k| (k.0, k.1) == (shape.0, id)).map(|k| PreActor(k.2));
        if let Some(p) = known.filter(|&p| self.contains(p) && p.hash().is_some() && has(p)) {
            return Some(p);
        }
        let with_entry = self.indexed(|i| i.with_compound.clone());
        let found = with_entry.into_iter().map(PreActor).find(|&p| p.hash().is_some() && has(p))?;
        let mut known = KNOWN.lock().unwrap();
        known.retain(|k| (k.0, k.1) != (shape.0, id));
        known.push((shape.0, id, found.0));
        Some(found)
    }

    /// The PreActor of the entry `hash` of a loaded map file. The game keeps a PreActor as the pair (PreActor, hash) and
    /// holds it while the PreActor still has that hash; so the index of the loaded files (made by one walk) is trusted while
    /// they are as it saw them, and a PreActor it names is taken only while it has the hash.
    pub fn find(&self, hash: u64) -> Option<PreActor> {
        let p = PreActor(self.indexed(|i| i.by_hash.get(&hash).copied())?);
        if p.hash() == Some(hash) {
            return Some(p);
        }
        // The game reused the PreActor: looked at again.
        INDEX.lock().unwrap().take();
        let p = PreActor(self.indexed(|i| i.by_hash.get(&hash).copied())?);
        (p.hash() == Some(hash)).then_some(p)
    }

    /// `f` over the index of the loaded map files' PreActors, made again when the files are not as it saw them: their
    /// groups, or the entries the map loader has placed (the BancModule's record of each, the same the game keeps). Where
    /// the loader's record is not known the index is made at every call.
    fn indexed<R>(&self, f: impl FnOnce(&Index) -> R) -> R {
        let groups = self.groups();
        let placed = crate::profile::engines::modulesystem::engine::banc::banc_module::BancModule::instance().and_then(|m| m.placed_stamp());
        let mut index = INDEX.lock().unwrap();
        if placed.is_none() || index.as_ref().is_none_or(|i| i.groups != groups || i.placed != placed) {
            let mut made = Index { groups: groups.clone(), placed, by_hash: HashMap::new(), with_compound: Vec::new() };
            self.walk(&groups, |p, hash, whole| {
                made.by_hash.insert(hash, p.0);
                // SAFETY: a PreActor of an array found readable whole.
                let compound = if whole { unsafe { p.static_compound_in_array() } } else { p.static_compound() };
                if compound.is_some() {
                    made.with_compound.push(p.0);
                }
                false
            });
            *index = Some(made);
        }
        f(index.as_ref().unwrap())
    }

    /// Whether `p` is one of its groups' PreActors.
    pub fn contains(&self, p: PreActor) -> bool {
        self.slots().holds(p.0)
    }

    /// Where its groups' PreActors are now.
    pub fn slots(&self) -> Slots {
        Slots { groups: self.groups(), size: PRE_ACTOR.get().map_or(0, |p| p.size) }
    }

    // Methods.

    /// Adds a PreActor of the type named `type_name` (a SafeString), filled in by `fill_in` (a delegate of the game's kind).
    /// In a map file's `group` it is as the file's own: the game makes its actor while the player is near, and keeps the
    /// PreActor until the file goes. In none, or in a group that is full, its actor is made now, and the game lets go of
    /// the PreActor with it. None if the game would not.
    /// # Safety
    /// On the thread that runs the game's scripts; `fill_in` stays valid for the call.
    pub unsafe fn add(&self, group: Option<u32>, type_name: u64, fill_in: u64) -> Option<PreActor> {
        let at = AT.get()?;
        let add = |group: u64| {
            let mut index = -1i32;
            let args = [self.0, group, &raw const type_name as u64, fill_in, &raw mut index as u64, 1];
            crate::guest::call(in_main(at.add) as usize, &args)
        };
        if let Some(added) = group.map(|g| add(g as u64)).filter(|&p| p != 0) {
            // The index of the files' PreActors does not have it.
            INDEX.lock().unwrap().take();
            self.sort_by_place();
            return Some(PreActor(added));
        }
        let added = add(at.no_group);
        if added == 0 {
            return None;
        }
        if crate::guest::call(in_main(at.spawn) as usize, &[added, REQUEST.as_ptr() as u64]) as u32 != 0 {
            self.free(PreActor(added));
            return None;
        }
        Some(PreActor(added))
    }

    /// Has the thread that asks for actors by distance sort the groups' PreActors by their places again, as the loader asks
    /// it when it has placed a file's entries: it looks for each where it was at the last sorting.
    pub fn sort_by_place(&self) {
        let Some(at) = AT.get() else { return };
        let Some(thread) = read_u64(in_main(at.by_distance)).filter(|&t| t != 0) else { return };
        // SAFETY: a member of the live object, which the game changes atomically too.
        let flags = unsafe { &*((thread + at.by_distance_flags) as *const std::sync::atomic::AtomicU32) };
        for flag in at.by_distance_sort {
            flags.fetch_or(flag, std::sync::atomic::Ordering::AcqRel);
        }
    }

    /// Lets go of a PreActor it added that has no actor.
    /// # Safety
    /// As `add`.
    pub unsafe fn free(&self, p: PreActor) {
        let Some(at) = AT.get() else { return };
        if let Some(let_go) = at.let_go {
            crate::guest::call(in_main(let_go) as usize, &[p.0]);
        }
        crate::guest::call(in_main(at.free) as usize, &[self.0, p.0]);
    }

    /// Asks it to make the actor of a map file's PreActor.
    /// # Safety
    /// As `add`.
    pub unsafe fn ask_spawn(&self, p: PreActor) {
        let Some(at) = AT.get() else { return };
        match at.ask_spawn {
            AskSpawn::Call(f) => {
                let how = [0u32; 2];
                crate::guest::call(in_main(f) as usize, &[p.0, how.as_ptr() as u64]);
            }
            // Where the game asks inline (it clears the bits that keep the actor from being made, then has it made), the
            // request spawn takes, which refuses one whose actor exists or is being made.
            AskSpawn::Spawn => {
                crate::guest::call(in_main(at.spawn) as usize, &[p.0, REQUEST.as_ptr() as u64]);
            }
        }
    }

    /// Takes a PreActor out of the world, or shows it again.
    /// # Safety
    /// As `add`.
    pub unsafe fn take_out(&self, p: PreActor) {
        let Some(at) = AT.get() else { return };
        match at.take_out {
            TakeOut::Call(f) => {
                crate::guest::call(in_main(f) as usize, &[p.0]);
            }
            // As the game's inline form: the taken-out bit set atomically; hidden only if nothing hid it before.
            TakeOut::Inline { flags, taken_out, hidden, hide } => {
                let word = &*((p.0 + flags) as *const std::sync::atomic::AtomicU32);
                let old = word.fetch_or(taken_out, std::sync::atomic::Ordering::AcqRel);
                if old & hidden == 0 {
                    crate::guest::call(in_main(hide) as usize, &[p.0]);
                }
            }
        }
    }

    pub unsafe fn show(&self, p: PreActor) {
        let Some(at) = AT.get() else { return };
        crate::guest::call(in_main(at.show) as usize, &[p.0]);
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    pub instance: usize,
    /// add: (mgr, group, const SafeString& type, delegate that fills it in, int* index, ready)
    pub add: usize,
    /// Lets go of an added PreActor that has no actor: (PreActor), then free (mgr, PreActor). Where the game frees alone,
    /// none.
    pub let_go: Option<usize>,
    pub free: usize,
    /// Makes a PreActor's actor: (PreActor, const request&)
    pub spawn: usize,
    /// Asks it to make the actor of a map file's PreActor.
    pub ask_spawn: AskSpawn,
    /// Takes a PreActor out of the world; shows it again: (PreActor)
    pub take_out: TakeOut,
    pub show: usize,
    /// Its two tables of groups (count, array), a loaded map file having one of a table's; and a group's room and PreActors.
    /// A group's number counts on from the first table into the second.
    pub group_tables: [(u64, u64); 2],
    pub group_stride: u64,
    pub group_capacity: u64,
    pub group_pre_actors: u64,
    /// No map file's group.
    pub no_group: u64,
    /// The static pointer to the thread that asks for the actors near the player, its flags, and those the loader sets, in
    /// order, to have the PreActors sorted by place again.
    pub by_distance: usize,
    pub by_distance_flags: u64,
    pub by_distance_sort: [u32; 2],
}

pub static AT: Given<At> = Given::new();

pub enum AskSpawn {
    /// The game's function: (PreActor, const int& how).
    Call(usize),
    /// None: spawn with the plain request.
    Spawn,
}

pub enum TakeOut {
    /// The game's function: (PreActor).
    Call(usize),
    /// Inline in the game: in the PreActor's flags word at `flags`, `taken_out` set; if none of `hidden` was set
    /// before, `hide` (PreActor) takes it out of the world.
    Inline { flags: u64, taken_out: u32, hidden: u32, hide: usize },
}

/// Where a version whose PlacementMgr keeps a record per map entity (not PreActors) has them: the record a live actor
/// made from one points at, and in a record the loaded map document and the entity's node in it.
pub struct RecordAt {
    pub document: u64,
    pub node: u64,
}

pub static RECORD_AT: Given<RecordAt> = Given::new();

/// A map entity a live actor was made from, as its record names it.
pub struct Entity {
    pub record: u64,
    pub hash: u64,
    pub type_name: String,
    pub translate: [f32; 3],
    /// Euler angles (radians) and scale, where the entity gives them.
    pub rotate: [f32; 3],
    pub scale: [f32; 3],
}

/// The map entity `actor` was made from, read through its record with the map document's own iterator.
/// # Safety
/// `actor` is a live actor of the game's registry.
pub unsafe fn entity_of_actor(actor: u64) -> Option<Entity> {
    RECORD_AT.get()?;
    entity(read_u64(actor + PLACEMENT_AT.get()?.actor_pre_actor).filter(|&r| r != 0)?)
}

/// The map entity `record` names, read with the map document's own iterator.
/// # Safety
/// `record` is one of the PlacementMgr's records.
pub unsafe fn entity(record: u64) -> Option<Entity> {
    use crate::profile::libs::byaml::iter::{node, ByamlIter};
    let at = RECORD_AT.get()?;
    let document = read_u64(record + at.document)?;
    let node_at = read_u64(record + at.node)?.checked_sub(document)?;
    // The document carries no size (32-bit offsets): its readable mapping bounds it.
    let len = crate::guest::memory::readable_len(document, u32::MAX as u64) as usize;
    let data = std::slice::from_raw_parts(document as *const u8, len);
    let entity = ByamlIter::at(data, node_at as usize).ok()?;
    let mut found = Entity { record, hash: 0, type_name: String::new(), translate: [0.0; 3], rotate: [0.0; 3], scale: [1.0; 3] };
    let vec3 = |i: u32, out: &mut [f32; 3]| -> Option<()> {
        let v = entity.try_get_iter_by_index(i).ok()??;
        for (k, c) in out.iter_mut().enumerate() {
            let d = v.get_byaml_data_by_index(k as u32).ok()?;
            if d.get_type() == node::FLOAT {
                *c = f32::from_bits(d.get_value());
            }
        }
        Some(())
    };
    for i in 0..entity.get_size().ok()? {
        let Ok((_, key)) = entity.get_byaml_data_and_key_name(i) else { continue };
        match key {
            "Gyaml" => found.type_name = entity.try_get_string_by_index(i).ok()??.to_string(),
            "Hash" => found.hash = entity.try_get_uint64_by_index(i).ok()??,
            "Translate" => vec3(i, &mut found.translate)?,
            "Rotate" => vec3(i, &mut found.rotate)?,
            "Scale" => vec3(i, &mut found.scale)?,
            _ => {}
        }
    }
    (found.hash != 0 && !found.type_name.is_empty()).then_some(found)
}
