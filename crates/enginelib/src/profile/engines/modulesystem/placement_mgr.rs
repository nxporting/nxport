// PlacementMgr: the PreActors of the loaded map files, in one group per file, and the functions with which the game adds a
// PreActor, makes its actor, and takes it out of the world and shows it again. (The binary names it in its script nodes'
// strings; its namespace is not shown.)

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::Given;

use super::pre_actor::{PreActor, Spawned, AT as PRE_ACTOR};

/// The game's PlacementMgr.
#[derive(Clone, Copy)]
pub struct PlacementMgr(pub u64);

/// What it asks for an actor with.
const REQUEST: [u64; 6] = [0, 0, 0, 0, 0, 1];

impl PlacementMgr {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        read_u64(base() + at.instance as u64).filter(|&m| m != 0).map(Self)
    }

    // Its members.

    /// Its groups' PreActor arrays: (first PreActor, room).
    fn groups(&self) -> Vec<(u64, u64)> {
        let Some(at) = AT.get() else { return Vec::new() };
        let (Some(count), Some(groups)) = (read_u32(self.0 + at.group_count), read_u64(self.0 + at.groups)) else {
            return Vec::new();
        };
        (0..count.min(4096) as u64)
            .filter_map(|i| {
                let group = groups + i * at.group_stride;
                let room = read_u32(group + at.group_capacity)?.min(0x10_0000);
                let first = read_u64(group + at.group_pre_actors).filter(|&a| a != 0)?;
                Some((first, room as u64))
            })
            .collect()
    }

    /// Goes through the PreActors of the loaded map files that are in use, until `stop`. On the game's thread.
    pub fn each(&self, mut stop: impl FnMut(PreActor, u64) -> bool) {
        let Some(size) = PRE_ACTOR.get().map(|p| p.size) else { return };
        for (first, room) in self.groups() {
            for p in (first..first + room * size).step_by(size as usize).map(PreActor) {
                if let Some(hash) = p.hash() {
                    if stop(p, hash) {
                        return;
                    }
                }
            }
        }
    }

    /// The PreActor of the entry `hash` of a loaded map file.
    pub fn find(&self, hash: u64) -> Option<PreActor> {
        let mut found = None;
        self.each(|p, h| {
            if h == hash {
                found = Some(p);
            }
            found.is_some()
        });
        found
    }

    /// The PreActors whose actors exist now and, with `near` (a position and a distance), all others there (the bodies of
    /// houses: the game draws those without an actor), sorted by actor type. On the game's thread, where none of them goes
    /// meanwhile.
    pub fn listed(&self, near: Option<([f32; 3], f32)>) -> Vec<Spawned> {
        let mut out = Vec::new();
        self.each(|p, hash| {
            let Some(at) = p.matrices().map(|m| m.0) else { return false };
            let actor = p.actor_position();
            let here = || near.is_some_and(|(c, far)| (0..3).map(|i| (c[i] - at[i]).powi(2)).sum::<f32>() <= far * far);
            if actor.is_some() || here() {
                let type_name = p.type_name().unwrap_or_else(|| "?".into());
                out.push(Spawned { pre_actor: p.0, hash, type_name, position: actor.unwrap_or(at) });
            }
            false
        });
        out.sort_by(|a, b| a.type_name.cmp(&b.type_name));
        out
    }

    /// Whether `p` is one of its groups' PreActors.
    pub fn contains(&self, p: PreActor) -> bool {
        let Some(size) = PRE_ACTOR.get().map(|p| p.size) else { return false };
        self.groups().into_iter().any(|(first, room)| p.0 >= first && p.0 < first + room * size && (p.0 - first) % size == 0)
    }

    // What the game does with it.

    /// Adds a PreActor of the type named `type_name` (a SafeString) in no map file's group, filled in by `fill_in` (a
    /// delegate of the game's kind), and makes its actor. None if the game would not.
    /// # Safety
    /// On the thread that runs the game's scripts; `fill_in` stays valid for the call.
    pub unsafe fn add(&self, type_name: u64, fill_in: u64) -> Option<PreActor> {
        let at = AT.get()?;
        let mut index = -1i32;
        let args = [self.0, at.no_group, &raw const type_name as u64, fill_in, &raw mut index as u64, 1];
        let added = crate::guest::call(base() as usize + at.add, &args);
        if added == 0 {
            return None;
        }
        if crate::guest::call(base() as usize + at.spawn, &[added, REQUEST.as_ptr() as u64]) as u32 != 0 {
            self.free(PreActor(added));
            return None;
        }
        Some(PreActor(added))
    }

    /// Lets go of a PreActor it added that has no actor.
    /// # Safety
    /// As `add`.
    pub unsafe fn free(&self, p: PreActor) {
        let Some(at) = AT.get() else { return };
        crate::guest::call(base() as usize + at.let_go, &[p.0]);
        crate::guest::call(base() as usize + at.free, &[self.0, p.0]);
    }

    /// Asks it to make the actor of a map file's PreActor.
    /// # Safety
    /// As `add`.
    pub unsafe fn ask_spawn(&self, p: PreActor) {
        let Some(at) = AT.get() else { return };
        let how = [0u32; 2];
        crate::guest::call(base() as usize + at.ask_spawn, &[p.0, how.as_ptr() as u64]);
    }

    /// Takes a PreActor out of the world, or shows it again.
    /// # Safety
    /// As `add`.
    pub unsafe fn take_out(&self, p: PreActor) {
        let Some(at) = AT.get() else { return };
        crate::guest::call(base() as usize + at.take_out, &[p.0]);
    }

    pub unsafe fn show(&self, p: PreActor) {
        let Some(at) = AT.get() else { return };
        crate::guest::call(base() as usize + at.show, &[p.0]);
    }
}

// Modified: the map files' loader's delegate that fills a PreActor in (fill_in_slot) now first gives the entry what the
// editor made of it (editor/live_edits.rs).

fn base() -> u64 {
    crate::guest::exec::crash_handler::get_guest_base() as u64
}

/// Where a version of the game keeps it (main + offset), its functions, and its members.
pub struct At {
    pub instance: usize,
    /// add: (mgr, group, const SafeString& type, delegate that fills it in, int* index, ready)
    pub add: usize,
    /// Lets go of an added PreActor that has no actor: (PreActor), then (mgr, PreActor).
    pub let_go: usize,
    pub free: usize,
    /// Makes a PreActor's actor: (PreActor, const request&)
    pub spawn: usize,
    /// Asks it to make the actor of a map file's PreActor: (PreActor, const int& how)
    pub ask_spawn: usize,
    /// Takes a PreActor out of the world, and shows it again: (PreActor)
    pub take_out: usize,
    pub show: usize,
    /// Its groups (count, array; one per loaded map file), and a group's room and PreActors.
    pub group_count: u64,
    pub groups: u64,
    pub group_stride: u64,
    pub group_capacity: u64,
    pub group_pre_actors: u64,
    /// No map file's group.
    pub no_group: u64,
}

pub static AT: Given<At> = Given::new();
