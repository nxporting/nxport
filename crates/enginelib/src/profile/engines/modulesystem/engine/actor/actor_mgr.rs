// Starting actors, and drawing them where they were moved, while the world stands still. An actor whose pause group a pause
// stops is made, but is neither started nor drawn until that ends; and it is drawn where it was, wherever it is put. Those
// that wait to be started are taken out of their groups until they are, and those moved until time runs again: it all but
// stands still for them too (engine::framework::sp_step_rate).

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::profile::engines::modulesystem::engine::system::pause_mgr;
use crate::profile::engines::modulesystem::pre_actor;
use crate::guest::memory::{read_u32, read_u64, write_u32};

/// Where a version of the game keeps what this reads (offsets), given by the game's profile.
pub struct Layout {
    /// ActorMgr's lists of the actors about to change state.
    pub lists: [u64; 3],
    pub list_node: u64,
    /// An actor: its state, its pause groups (hashes of their names), and its PreActor.
    pub state: u64,
    pub state_made: u32,
    pub pre_actor: u64,
    pub state_awake: u32,
    /// An actor's pause groups (hashes of their names).
    pub pause_groups: [u64; 2],
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The layout given; asked for only by what the profile set up after giving it.
fn l() -> &'static Layout {
    LAYOUT.get().expect("actor_mgr: no layout given")
}

/// More than there ever are.
const MAX: usize = 4096;

/// An actor taken out of its pause groups: its PreActor, the groups, and whether it was moved.
struct TakenOut {
    pre_actor: u64,
    groups: [u32; 2],
    moved: bool,
}

static TAKEN_OUT: Mutex<BTreeMap<u64, TakenOut>> = Mutex::new(BTreeMap::new());
/// Actors that go on, with their PreActors.
static GO_ON: Mutex<BTreeMap<u64, u64>> = Mutex::new(BTreeMap::new());
/// Points at the static pointer to ActorMgr (main + offset).
static MGR: OnceLock<usize> = OnceLock::new();

/// Sets this up for the running game.
pub fn install(mgr: usize) {
    if MGR.set(mgr).is_ok() {
        crate::profile::game_thread::each_frame(update);
    }
}

/// Each frame.
fn update() {
    let mut taken_out = TAKEN_OUT.lock().unwrap();
    let paused = pause_mgr::asked();
    taken_out.retain(|&actor, t| {
        if !is(actor, t.pre_actor) {
            return false;
        }
        let runs = paused && (t.moved || read_u32(actor + l().state) == Some(l().state_made));
        if !runs {
            set_groups(actor, t.groups);
        }
        runs
    });
    let mut go_on = GO_ON.lock().unwrap();
    if !paused {
        // Those that still want to say so again.
        return go_on.clear();
    }
    go_on.retain(|&actor, &mut pre_actor| is(actor, pre_actor));
    for (&actor, &pre_actor) in go_on.iter() {
        take_out(&mut taken_out, actor, pre_actor, true);
    }
    for actor in changing() {
        let Some(pre_actor) = read_u64(actor + l().pre_actor).filter(|&p| p != 0 && is(actor, p)) else { continue };
        if read_u32(actor + l().state) == Some(l().state_made) {
            take_out(&mut taken_out, actor, pre_actor, false);
        }
    }
}

/// Has an actor go on, should the world stand still. Its own update says so each time, before.
/// # Safety
/// `actor` is a live one.
pub unsafe fn goes_on(actor: u64) {
    GO_ON.lock().unwrap().insert(actor, *((actor + l().pre_actor) as *const u64));
}

/// Whether a PreActor's actor is there and awake.
pub fn awake(pre_actor: u64) -> bool {
    pre_actor::actor(pre_actor).is_some_and(|a| read_u32(a + l().state) == Some(l().state_awake))
}

/// Has the actor of a PreActor that was moved drawn where it is now, should the world stand still.
pub fn moved(pre_actor: u64) {
    let Some(actor) = pre_actor::actor(pre_actor).filter(|_| awake(pre_actor)) else { return };
    if pause_mgr::asked() {
        take_out(&mut TAKEN_OUT.lock().unwrap(), actor, pre_actor, true);
    }
}

fn take_out(taken_out: &mut BTreeMap<u64, TakenOut>, actor: u64, pre_actor: u64, moved: bool) {
    if let Some(t) = taken_out.get_mut(&actor) {
        t.moved |= moved;
        return;
    }
    if let [Some(a), Some(b)] = l().pause_groups.map(|at| read_u32(actor + at)) {
        set_groups(actor, [0; 2]);
        taken_out.insert(actor, TakenOut { pre_actor, groups: [a, b], moved });
    }
}

fn is(actor: u64, pre_actor: u64) -> bool {
    pre_actor::actor(pre_actor) == Some(actor)
}

fn set_groups(actor: u64, groups: [u32; 2]) {
    for (at, group) in l().pause_groups.into_iter().zip(groups) {
        write_u32(actor + at, group);
    }
}

/// The actors that are about to change state.
fn changing() -> Vec<u64> {
    let mut found = Vec::new();
    let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
    let mgr = MGR.get().and_then(|&m| read_u64(base + m as u64)).and_then(read_u64).filter(|&m| m != 0);
    let Some(mgr) = mgr else { return found };
    for list in l().lists.map(|at| mgr + at) {
        let Some(at) = read_u32(list + l().list_node) else { continue };
        let mut node = read_u64(list);
        while let Some(n) = node.filter(|&n| n != 0 && n != list && found.len() < MAX) {
            found.push(n.wrapping_sub(at as i32 as i64 as u64));
            node = read_u64(n);
        }
    }
    found
}
