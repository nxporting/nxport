// Adding entries to the world, and taking them out of it and putting them back, while the game runs, with the functions it
// spawns and removes them with itself. An entry added is in none of the loaded map files' groups of PreActors, so those
// added are kept here. All on the game's main thread, but for what reads the list.

use std::sync::{Mutex, OnceLock};

use super::{pause, pre_actor};
use crate::editor::backend::{rotation_matrix, Transform};
use crate::editor::{read_u32, read_u64};

/// Where the game's functions are (main + offset).
pub struct Addrs {
    /// Static pointer to PreActorMgr.
    pub mgr: usize,
    /// PreActorMgr's add: (mgr, group, const SafeString& type, delegate that fills it in, int* index, ready)
    pub add: usize,
    /// Lets go of an added PreActor that has no actor: (PreActor), then (mgr, PreActor).
    pub let_go: usize,
    pub free: usize,
    /// Makes a PreActor's actor: (PreActor, const request&)
    pub spawn: usize,
    /// Asks PlacementMgr to make the actor of a map file's PreActor: (PreActor, const int& how)
    pub ask_spawn: usize,
    /// Takes a PreActor out of the world, and shows it again.
    pub take_out: usize,
    pub show: usize,
    /// Actor: requestDelete(reason)
    pub delete_actor: usize,
    pub pause: pause::Addrs,
}

/// A PreActor's fields an entry's copy takes from it: its SRTHash, its parameters and physics in the map file,
/// its group, its type's name.
const COPIED: [(u64, usize); 5] = [(0x90, 4), (0xb0, 13), (0xc0, 13), (0xac, 2), (0xf8, 8)];
const PRE_ACTOR_TYPE: u64 = 0x18;
const PRE_ACTOR_ACTOR: u64 = 0x20;
const PRE_ACTOR_POSITION: u64 = 0x40;
const PRE_ACTOR_ROTATION: u64 = 0x4c;
const PRE_ACTOR_SCALE: u64 = 0x70;
const PRE_ACTOR_HASH: u64 = 0x88;
const PRE_ACTOR_FLAGS: u64 = 0x98;
const TYPE_NAME: u64 = 0x14;
/// PreActor flags: taken out; any reason it is not shown for; what a map file's loading sets.
const FLAG_TAKEN_OUT: u32 = 1 << 23;
const FLAGS_HIDDEN: u32 = 0x80_0783;
const FLAG_LOADED: u32 = 1 << 6;
/// No map file's group.
const NO_GROUP: u64 = 0xffff_ffff;
/// What PlacementMgr asks for an actor with.
const REQUEST: [u64; 6] = [0, 0, 0, 0, 0, 1];
/// An actor's state, and from when on it is drawn.
const ACTOR_STATE: u64 = 0x24;
const STATE_DRAWN: u32 = 4;

/// Frames a new actor is waited for, at most; the world is let go for to draw what was moved; and between two such steps.
const COMING_FRAMES: u32 = 600;
const STEP_FRAMES: u32 = 2;
const STEP_EVERY: u32 = 6;
/// Frames between two looks for what the map files now have.
const LOOK_EVERY: u32 = 60;

/// Where a PreActor of no group is in the list of those in use; nothing once the game has let go of it.
const PRE_ACTOR_IN_USE: u64 = 0x100;

/// An entry added: its PreActor and hash, and those of the entry it is a copy of.
#[derive(Clone, Copy)]
struct Added {
    pre_actor: u64,
    hash: u64,
    from: u64,
    from_hash: u64,
}

impl Added {
    /// Whether it is there still: the game lets go of one whose actor goes (broken, eaten, ...).
    fn lives(&self) -> bool {
        is(self.pre_actor, self.hash) && read_u64(self.pre_actor + PRE_ACTOR_IN_USE).is_some_and(|l| l != 0)
    }
}

struct World {
    added: Vec<Added>,
    /// New PreActors (with their hashes) whose actors are still being made, and for how many frames.
    coming: Vec<(u64, u64, u32)>,
    /// PreActors moved while the world stands still, not drawn there yet.
    moved: Vec<(u64, u64)>,
    frame: u32,
    /// The frame the last step for those began.
    stepped: u32,
}

static WORLD: Mutex<World> =
    Mutex::new(World { added: Vec::new(), coming: Vec::new(), moved: Vec::new(), frame: 0, stepped: 0 });
static ADDRS: OnceLock<Addrs> = OnceLock::new();

/// Sets this up for the running game.
pub fn install(addrs: Addrs) {
    if ADDRS.set(addrs).is_ok() {
        crate::editor::game_thread::each_frame(update);
    }
}

fn base() -> usize {
    crate::guest::exec::crash_handler::get_guest_base()
}

fn mgr(a: &Addrs) -> Option<u64> {
    read_u64((base() + a.mgr) as u64).filter(|&m| m != 0)
}

fn is(pre_actor: u64, hash: u64) -> bool {
    read_u64(pre_actor + PRE_ACTOR_HASH) == Some(hash)
}

/// The PreActor added as the entry `hash`.
pub fn added(hash: u64) -> Option<u64> {
    WORLD.lock().unwrap().added.iter().find(|a| a.hash == hash && a.lives()).map(|a| a.pre_actor)
}

/// The PreActors added.
pub fn all() -> Vec<u64> {
    WORLD.lock().unwrap().added.iter().filter(|a| a.lives()).map(|a| a.pre_actor).collect()
}

/// The PreActor of an entry of a loaded map file, or one added.
pub fn find(mgr: u64, hash: u64) -> Option<u64> {
    added(hash).or_else(|| pre_actor::find(mgr, hash))
}

/// Adds the entry `hash`, a copy of the entry `from_hash`.
pub fn add(from_hash: u64, hash: u64, t: &Transform) {
    let Some(a) = ADDRS.get() else { return };
    let Some(mgr) = mgr(a) else { return };
    if pre_actor::find(mgr, hash).is_some() {
        // Saved since, and loaded from its map file.
        return put_back(hash);
    }
    let Some(from) = find(mgr, from_hash).filter(|_| added(hash).is_none()) else { return };
    let Some(name) = read_u64(from + PRE_ACTOR_TYPE).map(|t| t + TYPE_NAME) else { return };
    let vtable = [fill_in as *const () as usize];
    let init = FillIn { vtable: vtable.as_ptr(), from, hash, transform: *t };
    let mut index = -1i32;
    // SAFETY: the game's functions and its live objects, on the thread that runs its scripts.
    let pre_actor = unsafe {
        let args =
            [mgr, NO_GROUP, &raw const name as u64, &raw const init as u64, &raw mut index as u64, 1];
        let added = crate::guest::call(base() + a.add, &args);
        if added != 0 && crate::guest::call(base() + a.spawn, &[added, REQUEST.as_ptr() as u64]) as u32 != 0 {
            println!("[!] Editor: the game would not make a copy of {from_hash:#x}");
            crate::guest::call(base() + a.let_go, &[added]);
            crate::guest::call(base() + a.free, &[mgr, added]);
            return;
        }
        added
    };
    if pre_actor != 0 {
        let mut w = WORLD.lock().unwrap();
        w.added.push(Added { pre_actor, hash, from, from_hash });
        w.coming.push((pre_actor, hash, 0));
    }
}

/// The game's delegate that fills a new PreActor in.
#[repr(C)]
struct FillIn {
    vtable: *const usize,
    from: u64,
    hash: u64,
    transform: Transform,
}

unsafe extern "C" fn fill_in(this: *const FillIn, pre_actor: u64) {
    let FillIn { from, hash, transform: t, .. } = &*this;
    for (at, size) in COPIED {
        std::ptr::copy_nonoverlapping((from + at) as *const u8, (pre_actor + at) as *mut u8, size);
    }
    *((pre_actor + PRE_ACTOR_POSITION) as *mut [f32; 3]) = t.position;
    *((pre_actor + PRE_ACTOR_ROTATION) as *mut [f32; 9]) = rotation_matrix(t.rotation);
    *((pre_actor + PRE_ACTOR_SCALE) as *mut [f32; 3]) = t.scale;
    *((pre_actor + PRE_ACTOR_HASH) as *mut u64) = *hash;
    flags(pre_actor).fetch_or(FLAG_LOADED, std::sync::atomic::Ordering::SeqCst);
}

unsafe fn flags<'a>(pre_actor: u64) -> &'a std::sync::atomic::AtomicU32 {
    &*((pre_actor + PRE_ACTOR_FLAGS) as *const std::sync::atomic::AtomicU32)
}

/// Takes the entry `hash` out of the world.
pub fn take_out(hash: u64) {
    let Some(a) = ADDRS.get() else { return };
    let Some(mgr) = mgr(a) else { return };
    if let Some(pre_actor) = added(hash) {
        WORLD.lock().unwrap().added.retain(|x| x.hash != hash);
        remove_added(a, mgr, pre_actor);
    } else if let Some(pre_actor) = pre_actor::find(mgr, hash) {
        // SAFETY: as in add.
        unsafe { crate::guest::call(base() + a.take_out, &[pre_actor]) };
        delete_actor(a, pre_actor);
    }
}

fn delete_actor(a: &Addrs, pre_actor: u64) {
    if let Some(actor) = pre_actor::actor(pre_actor) {
        // SAFETY: as in add.
        unsafe { crate::guest::call(base() + a.delete_actor, &[actor, 0]) };
    }
}

/// Removes a PreActor that was added: the game lets go of it with its actor, if it has one or had.
fn remove_added(a: &Addrs, mgr: u64, pre_actor: u64) {
    if read_u64(pre_actor + PRE_ACTOR_ACTOR) != Some(0) {
        delete_actor(a, pre_actor);
    } else {
        // SAFETY: as in add.
        unsafe {
            crate::guest::call(base() + a.let_go, &[pre_actor]);
            crate::guest::call(base() + a.free, &[mgr, pre_actor]);
        }
    }
}

/// Puts an entry of a loaded map file that was taken out back.
pub fn put_back(hash: u64) {
    let Some(a) = ADDRS.get() else { return };
    let Some(pre_actor) = mgr(a).and_then(|m| pre_actor::find(m, hash)) else { return };
    // SAFETY: as in add; the PreActor was found among the live ones.
    unsafe {
        let before = flags(pre_actor).fetch_and(!FLAG_TAKEN_OUT, std::sync::atomic::Ordering::SeqCst);
        if before & FLAGS_HIDDEN == FLAG_TAKEN_OUT {
            crate::guest::call(base() + a.show, &[pre_actor]);
        }
        let how = [0u32; 2];
        crate::guest::call(base() + a.ask_spawn, &[pre_actor, how.as_ptr() as u64]);
    }
    WORLD.lock().unwrap().coming.push((pre_actor, hash, 0));
}

/// Has an entry that was moved drawn where it is, should the world stand still.
pub fn moved(pre_actor: u64, hash: u64) {
    if pause::asked() {
        let mut w = WORLD.lock().unwrap();
        if !w.moved.contains(&(pre_actor, hash)) {
            w.moved.push((pre_actor, hash));
        }
    }
}

/// Between two frames: while the world stands still, lets it go for a few frames where an actor just made is to be finished
/// or one that was moved to be drawn there; and removes the copies that the map files have now loaded themselves, or whose
/// originals' files have gone.
fn update() {
    let Some(a) = ADDRS.get() else { return };
    let mut gone = Vec::new();
    let mut placed = Vec::new();
    let (look, let_go);
    {
        let mut w = WORLD.lock().unwrap();
        w.frame = w.frame.wrapping_add(1);
        look = w.frame % LOOK_EVERY == 0 && !w.added.is_empty();
        let mut unfinished = false;
        w.coming.retain_mut(|(pre_actor, hash, frames)| {
            *frames += 1;
            let state = pre_actor::actor(*pre_actor).and_then(|x| read_u32(x + ACTOR_STATE));
            let drawn = state.is_some_and(|s| s >= STATE_DRAWN);
            if drawn && is(*pre_actor, *hash) {
                placed.push((*pre_actor, *hash));
            }
            let wait = !drawn && is(*pre_actor, *hash) && *frames < COMING_FRAMES;
            unfinished |= wait && state.is_some();
            wait
        });
        let since = w.frame.wrapping_sub(w.stepped);
        if since >= STEP_EVERY && !w.moved.is_empty() {
            w.stepped = w.frame;
        } else if since == STEP_FRAMES {
            placed.append(&mut w.moved);
        }
        let_go = unfinished || w.frame.wrapping_sub(w.stepped) < STEP_FRAMES;
        w.added.retain(|x| {
            let keep = x.lives() && is(x.from, x.from_hash);
            if !keep && x.lives() {
                gone.push(x.pre_actor);
            }
            keep
        });
    }
    pause::hold_off(a.pause, let_go);
    let Some(mgr) = mgr(a) else { return };
    if look {
        let hashes: Vec<u64> = WORLD.lock().unwrap().added.iter().map(|x| x.hash).collect();
        for hash in hashes.into_iter().filter(|&h| pre_actor::find(mgr, h).is_some()) {
            let mut w = WORLD.lock().unwrap();
            gone.extend(w.added.iter().filter(|x| x.hash == hash).map(|x| x.pre_actor));
            w.added.retain(|x| x.hash != hash);
        }
    }
    for pre_actor in gone {
        remove_added(a, mgr, pre_actor);
    }
    // Standing still again, what came is where it was placed, not where it has fallen to meanwhile.
    if pause::asked() {
        for (pre_actor, hash) in placed {
            if let Some(p) = pre_actor::read(pre_actor).filter(|p| p.hash == hash) {
                pre_actor::set_transform(pre_actor, &p.transform);
            }
        }
    }
}
