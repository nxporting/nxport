// Adding entries to the world, and taking them out of it and putting them back, while the game runs, with the functions it
// spawns and removes them with itself. An entry added is in none of the loaded map files' groups of PreActors, so those
// added are kept here; and so is what was changed, for when the game loads a map file again: it keeps the files it has read
// a good while, so that what was saved since is not in them. All on the game's main thread, but for what reads the lists.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use super::engine::actor::actor_mgr;
use super::{pre_actor, pre_actor_renderer};
use crate::profile::engines::modulesystem::editor::objects::{rotation_matrix, Transform};
use crate::guest::memory::read_u64;

/// Where a version of the game keeps what this reads (offsets), given by the game's profile.
pub struct Layout {
    pub pre_actor_type: u64,
    pub pre_actor_actor: u64,
    pub pre_actor_position: u64,
    pub pre_actor_rotation: u64,
    pub pre_actor_scale: u64,
    pub pre_actor_hash: u64,
    pub pre_actor_flags: u64,
    pub type_name: u64,
    /// PreActor flags: taken out; any reason it is not shown for.
    pub flag_taken_out: u32,
    pub flags_hidden: u32,
    /// One of the flags the loader gives it of its entry.
    pub flag_of_entry: u32,
    /// No map file's group.
    pub no_group: u64,
    /// Where a PreActor of no group is in the list of those in use; nothing once the game has let go of it.
    pub pre_actor_in_use: u64,
    /// The loader's delegate: the entry it has read, and where its map file is placed (a 3x4 matrix, by rows). An entry: where
    /// it is, its angles and scale, and its hash.
    pub delegate_entry: u64,
    pub delegate_placed: u64,
    pub entry_position: u64,
    pub entry_rotation: u64,
    pub entry_scale: u64,
    pub entry_hash: u64,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The layout given; asked for only by what the profile set up after giving it.
fn l() -> &'static Layout {
    LAYOUT.get().expect("placement_mgr: no layout given")
}

/// Where the game's functions are (main + offset).
pub struct Addrs {
    /// Static pointer to PlacementMgr.
    pub mgr: usize,
    /// PlacementMgr's add: (mgr, group, const SafeString& type, delegate that fills it in, int* index, ready)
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
    /// Where the delegate with which the map files' loader fills a PreActor in has its function, and that: (the delegate,
    /// the PreActor)
    pub fill_in_slot: usize,
    pub fill_in: usize,
}

/// A PreActor's fields an entry's copy takes from it: its SRTHash, its parameters and physics in the map file,
/// its group, its type's name.
const COPIED: [(u64, usize); 5] = [(0x90, 4), (0xb0, 13), (0xc0, 13), (0xac, 2), (0xf8, 8)];
/// What PlacementMgr asks for an actor with.
const REQUEST: [u64; 6] = [0, 0, 0, 0, 0, 1];

/// An entry added: its PreActor and hash, and those of the entry it is a copy of.
#[derive(Clone, Copy)]
struct Added {
    pre_actor: u64,
    hash: u64,
    from: u64,
    from_hash: u64,
}

/// What the editor has made of an entry.
#[derive(Clone, Copy, Default)]
struct Edit {
    place: Option<Transform>,
    out: bool,
    /// The entry it is a copy of.
    copy_of: Option<u64>,
}

impl Added {
    /// Whether it is there still: the game lets go of one whose actor goes (broken, eaten, ...).
    fn lives(&self) -> bool {
        is(self.pre_actor, self.hash) && read_u64(self.pre_actor + l().pre_actor_in_use).is_some_and(|l| l != 0)
    }
}

struct World {
    added: Vec<Added>,
    /// What was changed, by the entries' hashes.
    edits: BTreeMap<u64, Edit>,
}

static WORLD: Mutex<World> = Mutex::new(World {
    added: Vec::new(),
    edits: BTreeMap::new(),
});
static ADDRS: OnceLock<Addrs> = OnceLock::new();

/// Sets this up for the game, before its code runs.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: Addrs) {
    match crate::guest::hook::Override::new(base, mem_space, addrs.fill_in_slot, addrs.fill_in, crate::hle!(load(_, _))) {
        Ok(o) => o.set(true),
        Err(e) => println!("[!] Placing: main+{:#x}: {e} (not the loader's)", addrs.fill_in_slot),
    }
    if ADDRS.set(addrs).is_ok() {
        crate::profile::game_thread::each_frame(update);
    }
}

fn base() -> usize {
    crate::guest::exec::crash_handler::get_guest_base()
}

fn mgr(a: &Addrs) -> Option<u64> {
    read_u64((base() + a.mgr) as u64).filter(|&m| m != 0)
}

fn is(pre_actor: u64, hash: u64) -> bool {
    read_u64(pre_actor + l().pre_actor_hash) == Some(hash)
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

fn edit(hash: u64, change: impl FnOnce(&mut Edit)) {
    change(WORLD.lock().unwrap().edits.entry(hash).or_default());
}

/// Adds the entry `hash`, a copy of the entry `from_hash`.
pub fn add(from_hash: u64, hash: u64, t: &Transform) {
    edit(hash, |e| *e = Edit { place: Some(*t), out: false, copy_of: Some(from_hash) });
    make(from_hash, hash, t);
}

fn make(from_hash: u64, hash: u64, t: &Transform) {
    let Some(a) = ADDRS.get() else { return };
    let Some(mgr) = mgr(a) else { return };
    if pre_actor::find(mgr, hash).is_some() {
        // Saved since, and loaded from its map file.
        return show(hash);
    }
    let Some(from) = find(mgr, from_hash).filter(|_| added(hash).is_none()) else { return };
    let Some(name) = read_u64(from + l().pre_actor_type).map(|t| t + l().type_name) else { return };
    let vtable = [fill_in as *const () as usize];
    let init = FillIn { vtable: vtable.as_ptr(), from, hash, transform: *t };
    let mut index = -1i32;
    // SAFETY: the game's functions and its live objects, on the thread that runs its scripts.
    let pre_actor = unsafe {
        let args =
            [mgr, l().no_group, &raw const name as u64, &raw const init as u64, &raw mut index as u64, 1];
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
        WORLD.lock().unwrap().added.push(Added { pre_actor, hash, from, from_hash });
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
    *((pre_actor + l().pre_actor_position) as *mut [f32; 3]) = t.position;
    *((pre_actor + l().pre_actor_rotation) as *mut [f32; 9]) = rotation_matrix(t.rotation);
    *((pre_actor + l().pre_actor_scale) as *mut [f32; 3]) = t.scale;
    *((pre_actor + l().pre_actor_hash) as *mut u64) = *hash;
    let of_entry = flags(*from).load(std::sync::atomic::Ordering::SeqCst) & l().flag_of_entry;
    flags(pre_actor).fetch_or(of_entry, std::sync::atomic::Ordering::SeqCst);
}

unsafe fn flags<'a>(pre_actor: u64) -> &'a std::sync::atomic::AtomicU32 {
    &*((pre_actor + l().pre_actor_flags) as *const std::sync::atomic::AtomicU32)
}

/// Takes the entry `hash` out of the world.
pub fn take_out(hash: u64) {
    edit(hash, |e| e.out = true);
    hide(hash);
}

fn hide(hash: u64) {
    let Some(a) = ADDRS.get() else { return };
    let Some(mgr) = mgr(a) else { return };
    if let Some(pre_actor) = added(hash) {
        WORLD.lock().unwrap().added.retain(|x| x.hash != hash);
        remove_added(a, mgr, pre_actor);
    } else if let Some(pre_actor) = pre_actor::find(mgr, hash) {
        // SAFETY: as in add.
        unsafe { crate::guest::call(base() + a.take_out, &[pre_actor]) };
        pre_actor_renderer::show(pre_actor, false);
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
    if read_u64(pre_actor + l().pre_actor_actor) != Some(0) {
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
    edit(hash, |e| e.out = false);
    show(hash);
}

fn show(hash: u64) {
    let Some(a) = ADDRS.get() else { return };
    let Some(pre_actor) = mgr(a).and_then(|m| pre_actor::find(m, hash)) else { return };
    // SAFETY: as in add; the PreActor was found among the live ones.
    unsafe {
        let before = flags(pre_actor).fetch_and(!l().flag_taken_out, std::sync::atomic::Ordering::SeqCst);
        if before & l().flags_hidden == l().flag_taken_out {
            crate::guest::call(base() + a.show, &[pre_actor]);
            pre_actor_renderer::show(pre_actor, true);
        }
        let how = [0u32; 2];
        crate::guest::call(base() + a.ask_spawn, &[pre_actor, how.as_ptr() as u64]);
    }
}

/// How far from its place an actor has wandered off (metres).
const WANDERED: f32 = 0.1;

/// Puts the actors that have wandered from where the map files place them back. Those that sleep stay: the game keeps
/// their places itself.
pub fn put_all_back(mgr: u64) {
    let mut count = 0;
    for s in pre_actor::listed(mgr, None) {
        let Some(p) = pre_actor::read(s.pre_actor) else { continue };
        let off = (0..3).map(|k| (s.position[k] - p.transform.position[k]).powi(2)).sum::<f32>().sqrt();
        if off > WANDERED && actor_mgr::awake(s.pre_actor) {
            pre_actor::set_transform(s.pre_actor, &p.transform);
            actor_mgr::moved(s.pre_actor);
            count += 1;
        }
    }
    println!("[+] Editor: {count} objects put back in their places");
}

/// Places an entry, now or once its map file is loaded.
pub fn place(hash: u64, to: &Transform) {
    edit(hash, |e| e.place = Some(*to));
    let pre_actor = ADDRS.get().and_then(mgr).and_then(|m| find(m, hash));
    if let Some(pre_actor) = pre_actor {
        pre_actor::set_transform(pre_actor, to);
        actor_mgr::moved(pre_actor);
    }
}

/// An entry was moved. Has it drawn where it is, should the world stand still.
pub fn moved(pre_actor: u64, hash: u64, to: &Transform) {
    edit(hash, |e| e.place = Some(*to));
    actor_mgr::moved(pre_actor);
}

/// The game loads an entry of a map file: it gets what the editor has made of it. On any of the game's threads.
#[cfg(nx_runtime)]
unsafe extern "C" fn load(delegate: u64, pre_actor: u64) {
    let Some(a) = ADDRS.get() else { return };
    let entry = *((delegate + l().delegate_entry) as *const u64);
    let hash = *((entry + l().entry_hash) as *const u64);
    let (edit, copied) = {
        let w = WORLD.lock().unwrap();
        (w.edits.get(&hash).copied(), w.edits.values().any(|e| e.copy_of == Some(hash)))
    };
    let placed = *(*((delegate + l().delegate_placed) as *const u64) as *const [f32; 12]);
    if let Some(t) = edit.and_then(|e| e.place).and_then(|t| t.relative_to(&placed)) {
        *((entry + l().entry_position) as *mut [f32; 3]) = t.position;
        *((entry + l().entry_rotation) as *mut [f32; 3]) = t.rotation;
        *((entry + l().entry_scale) as *mut [f32; 3]) = t.scale;
    }
    crate::guest::call(base() + a.fill_in, &[delegate, pre_actor]);
    if edit.is_some_and(|e| e.out) {
        flags(pre_actor).fetch_or(l().flag_taken_out, std::sync::atomic::Ordering::SeqCst);
    }
    if edit.is_some() || copied {
        crate::profile::game_thread::post(move || loaded(hash));
    }
}

/// An entry that was changed, or copied, was loaded.
fn loaded(hash: u64) {
    let Some(a) = ADDRS.get() else { return };
    let Some(mgr) = mgr(a) else { return };
    // One added, and saved since.
    if let Some(pre_actor) = added(hash) {
        WORLD.lock().unwrap().added.retain(|x| x.hash != hash);
        remove_added(a, mgr, pre_actor);
    }
    let edits = WORLD.lock().unwrap().edits.clone();
    if edits.get(&hash).is_some_and(|e| e.out) {
        hide(hash);
    }
    copy(mgr, hash, &edits);
}

/// Adds the copies of an entry, and theirs.
fn copy(mgr: u64, from: u64, edits: &BTreeMap<u64, Edit>) {
    for (&hash, edit) in edits.iter().filter(|(_, e)| e.copy_of == Some(from)) {
        if let (Some(place), false) = (edit.place, edit.out) {
            if added(hash).is_none() && pre_actor::find(mgr, hash).is_none() {
                make(from, hash, &place);
                copy(mgr, hash, edits);
            }
        }
    }
}

/// Each frame: removes the copies whose originals' map files have gone.
fn update() {
    let Some(a) = ADDRS.get() else { return };
    let mut gone = Vec::new();
    WORLD.lock().unwrap().added.retain(|x| {
        let keep = x.lives() && is(x.from, x.from_hash);
        if !keep && x.lives() {
            gone.push(x.pre_actor);
        }
        keep
    });
    let Some(mgr) = mgr(a) else { return };
    for pre_actor in gone {
        remove_added(a, mgr, pre_actor);
    }
}
