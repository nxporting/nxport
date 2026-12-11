// Starting actors while the world stands still. An actor whose pause group a pause stops is made, but is neither started
// nor drawn until that ends. Those that wait to be started are taken out of their groups until they are.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use super::{pause, pre_actor};
use crate::editor::{read_u32, read_u64, write_u32};

/// ActorMgr's lists of the actors that are about to change state, and where a list has its nodes in them.
const LISTS: [u64; 3] = [0x3c0, 0x3d8, 0x3f0];
const LIST_NODE: u64 = 0x14;
/// An actor: its state, its pause groups (hashes of their names), and its PreActor.
const STATE: u64 = 0x24;
const STATE_MADE: u32 = 3;
const PAUSE_GROUPS: [u64; 2] = [0x3f4, 0x3f8];
const PRE_ACTOR: u64 = 0x370;
/// More than there ever are.
const MAX: usize = 4096;

/// The actors taken out of their pause groups: their PreActors and the groups.
static TAKEN_OUT: Mutex<BTreeMap<u64, (u64, [u32; 2])>> = Mutex::new(BTreeMap::new());
/// Points at the static pointer to ActorMgr (main + offset).
static MGR: OnceLock<usize> = OnceLock::new();

/// Sets this up for the running game.
pub fn install(mgr: usize) {
    if MGR.set(mgr).is_ok() {
        crate::editor::game_thread::each_frame(update);
    }
}

/// Between two frames.
fn update() {
    let mut taken_out = TAKEN_OUT.lock().unwrap();
    let paused = pause::asked();
    taken_out.retain(|&actor, &mut (pre_actor, groups)| {
        if !is(actor, pre_actor) {
            return false;
        }
        let waits = paused && read_u32(actor + STATE) == Some(STATE_MADE);
        if !waits {
            set_groups(actor, groups);
        }
        waits
    });
    if !paused {
        return;
    }
    for actor in changing() {
        let Some(pre_actor) = read_u64(actor + PRE_ACTOR).filter(|&p| p != 0 && is(actor, p)) else { continue };
        if read_u32(actor + STATE) != Some(STATE_MADE) || taken_out.contains_key(&actor) {
            continue;
        }
        if let [Some(a), Some(b)] = PAUSE_GROUPS.map(|at| read_u32(actor + at)) {
            set_groups(actor, [0; 2]);
            taken_out.insert(actor, (pre_actor, [a, b]));
        }
    }
}

fn is(actor: u64, pre_actor: u64) -> bool {
    pre_actor::actor(pre_actor) == Some(actor)
}

fn set_groups(actor: u64, groups: [u32; 2]) {
    for (at, group) in PAUSE_GROUPS.into_iter().zip(groups) {
        write_u32(actor + at, group);
    }
}

/// The actors that are about to change state.
fn changing() -> Vec<u64> {
    let mut found = Vec::new();
    let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
    let mgr = MGR.get().and_then(|&m| read_u64(base + m as u64)).and_then(read_u64).filter(|&m| m != 0);
    let Some(mgr) = mgr else { return found };
    for list in LISTS.map(|at| mgr + at) {
        let Some(at) = read_u32(list + LIST_NODE) else { continue };
        let mut node = read_u64(list);
        while let Some(n) = node.filter(|&n| n != 0 && n != list && found.len() < MAX) {
            found.push(n.wrapping_sub(at as i32 as i64 as u64));
            node = read_u64(n);
        }
    }
    found
}
