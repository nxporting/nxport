// Starting actors, and drawing them where they were moved, while the world stands still. An actor whose pause group a pause
// stops is made, but is neither started nor drawn until that ends; and it is drawn where it was, wherever it is put. Those
// that wait to be started are taken out of their groups until they are, and those moved for a moment.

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

/// An actor taken out of its pause groups: its PreActor, the groups, and for how many frames more where it has started.
struct TakenOut {
    pre_actor: u64,
    groups: [u32; 2],
    frames: u32,
}

static TAKEN_OUT: Mutex<BTreeMap<u64, TakenOut>> = Mutex::new(BTreeMap::new());
/// For how many frames an actor that was moved runs.
const MOVED_FRAMES: u32 = 2;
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
    taken_out.retain(|&actor, t| {
        if !is(actor, t.pre_actor) {
            return false;
        }
        let runs = paused && (t.frames > 0 || read_u32(actor + STATE) == Some(STATE_MADE));
        t.frames = t.frames.saturating_sub(1);
        if !runs {
            set_groups(actor, t.groups);
        }
        runs
    });
    if !paused {
        return;
    }
    for actor in changing() {
        let Some(pre_actor) = read_u64(actor + PRE_ACTOR).filter(|&p| p != 0 && is(actor, p)) else { continue };
        if read_u32(actor + STATE) == Some(STATE_MADE) {
            take_out(&mut taken_out, actor, pre_actor, 0);
        }
    }
}

/// Runs the actor of a PreActor that was moved for a moment, should the world stand still.
pub fn moved(pre_actor: u64) {
    if let Some(actor) = pre_actor::actor(pre_actor).filter(|_| pause::asked()) {
        take_out(&mut TAKEN_OUT.lock().unwrap(), actor, pre_actor, MOVED_FRAMES);
    }
}

fn take_out(taken_out: &mut BTreeMap<u64, TakenOut>, actor: u64, pre_actor: u64, frames: u32) {
    if let Some(t) = taken_out.get_mut(&actor) {
        t.frames = t.frames.max(frames);
    } else if let [Some(a), Some(b)] = PAUSE_GROUPS.map(|at| read_u32(actor + at)) {
        set_groups(actor, [0; 2]);
        taken_out.insert(actor, TakenOut { pre_actor, groups: [a, b], frames });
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
