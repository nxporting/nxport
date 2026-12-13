// engine::actor::ActorMgr: the live actors, and its lists of those about to change state.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::Given;

use super::actor::Actor;

/// The game's ActorMgr.
#[derive(Clone, Copy)]
pub struct ActorMgr(u64);

/// More than there ever are.
const MAX: usize = 4096;

impl ActorMgr {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
        read_u64(base + at.instance as u64).and_then(read_u64).filter(|&m| m != 0).map(Self)
    }

    /// The actors about to change state (its three lists).
    pub fn changing(&self) -> Vec<Actor> {
        let mut found = Vec::new();
        let Some(at) = AT.get() else { return found };
        for list in at.lists.map(|o| self.0 + o) {
            // Each list keeps the offset of its node in an actor.
            let Some(node_at) = read_u32(list + at.list_node) else { continue };
            let mut node = read_u64(list);
            while let Some(n) = node.filter(|&n| n != 0 && n != list && found.len() < MAX) {
                found.push(Actor(n.wrapping_sub(node_at as i32 as i64 as u64)));
                node = read_u64(n);
            }
        }
        found
    }
}

// Modified: none.

/// Where a version of the game keeps it (main + offset of the pointer to its static), and its members.
pub struct At {
    pub instance: usize,
    pub lists: [u64; 3],
    pub list_node: u64,
}

pub static AT: Given<At> = Given::new();
