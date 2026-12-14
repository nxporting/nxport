// Live edits: entries added to the world, taken out of it and put back, and moved, while the game runs, with the functions
// it spawns and removes them with itself (PlacementMgr). An entry added is in none of the loaded map files' groups of
// PreActors, so those added are kept here; and so is what was changed, for when the game loads a map file again: it keeps
// the files it has read a good while, so what was saved since is not in them. All on the game's main thread, but for what
// reads the lists and the loader's delegate.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::profile::engines::modulesystem::editor::freeze;
use crate::profile::engines::modulesystem::editor::objects::{rotation_matrix, Transform};
use crate::profile::engines::modulesystem::placement_mgr::PlacementMgr;
use crate::profile::engines::modulesystem::pre_actor::PreActor;
use crate::profile::engines::modulesystem::pre_actor_renderer;
use crate::profile::given::Given;

/// An entry added: its PreActor and hash, and those of the entry it is a copy of.
#[derive(Clone, Copy)]
struct Added {
    pre_actor: PreActor,
    hash: u64,
    from: PreActor,
    from_hash: u64,
}

impl Added {
    /// Whether it is there still: the game lets go of one whose actor goes (broken, eaten, ...).
    fn lives(&self) -> bool {
        self.pre_actor.hash() == Some(self.hash) && self.pre_actor.in_use()
    }
}

/// What the editor has made of an entry.
#[derive(Clone, Copy, Default)]
struct Edit {
    place: Option<Transform>,
    out: bool,
    /// The entry it is a copy of.
    copy_of: Option<u64>,
}

struct World {
    added: Vec<Added>,
    /// What was changed, by the entries' hashes.
    edits: BTreeMap<u64, Edit>,
}

static WORLD: Mutex<World> = Mutex::new(World { added: Vec::new(), edits: BTreeMap::new() });

// Hooks: the map files' loader's delegate that fills a PreActor in (its function in the delegate's vtable)
// now first gives the entry what the editor made of it (load).

/// Sets this up for the game, before its code runs: the map files' loader's delegate that fills a PreActor in (its function
/// at main + `fill_in_slot`) calls `load` first.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, fill_in_slot: usize, at: At) {
    FILL_IN.store(mem_space.make_hle_trampoline(crate::hle!(fill_in(_, _))) as usize, Ordering::Relaxed);
    let fill_in = at.fill_in;
    AT.give(at);
    match crate::guest::hook::Override::new(base, mem_space, fill_in_slot, fill_in, crate::hle!(load(_, _))) {
        Ok(o) => o.set(true),
        Err(e) => println!("[!] Placing: main+{fill_in_slot:#x}: {e} (not the loader's)"),
    }
    crate::profile::game_thread::each_frame(update);
}

/// The PreActor added as the entry `hash`.
pub fn added(hash: u64) -> Option<PreActor> {
    WORLD.lock().unwrap().added.iter().find(|a| a.hash == hash && a.lives()).map(|a| a.pre_actor)
}

/// The PreActors added.
pub fn all() -> Vec<PreActor> {
    WORLD.lock().unwrap().added.iter().filter(|a| a.lives()).map(|a| a.pre_actor).collect()
}

/// The PreActor of an entry of a loaded map file, or one added.
pub fn find(hash: u64) -> Option<PreActor> {
    added(hash).or_else(|| PlacementMgr::instance()?.find(hash))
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
    let Some(mgr) = PlacementMgr::instance() else { return };
    if mgr.find(hash).is_some() {
        // Saved since, and loaded from its map file.
        return show(hash);
    }
    let Some(from) = find(from_hash).filter(|_| added(hash).is_none()) else { return };
    let Some(name) = from.type_name_ptr() else { return };
    let vtable = [FILL_IN.load(Ordering::Relaxed)];
    if vtable[0] == 0 {
        return;
    }
    let init = FillIn { vtable: vtable.as_ptr(), from, hash, transform: *t };
    // SAFETY: the game's functions and its live objects, on the thread that runs its scripts; `init` outlives the call.
    match unsafe { mgr.add(name, &raw const init as u64) } {
        Some(pre_actor) => WORLD.lock().unwrap().added.push(Added { pre_actor, hash, from, from_hash }),
        None => println!("[!] Editor: the game would not make a copy of {from_hash:#x}"),
    }
}

/// The game's kind of delegate that fills a new PreActor in: as a copy of `from`, at `transform`, as the entry `hash`.
#[repr(C)]
struct FillIn {
    vtable: *const usize,
    from: PreActor,
    hash: u64,
    transform: Transform,
}

/// `fill_in` as the game calls it: a trampoline (made at install), which code that runs lifted can call too.
static FILL_IN: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn fill_in(this: u64, pre_actor: u64) {
    let FillIn { from, hash, transform: t, .. } = &*(this as *const FillIn);
    let p = PreActor(pre_actor);
    p.copy_entry_from(*from);
    p.write_placement(t.position, rotation_matrix(t.rotation), t.scale, *hash);
}

/// Takes the entry `hash` out of the world.
pub fn take_out(hash: u64) {
    edit(hash, |e| e.out = true);
    hide(hash);
}

fn hide(hash: u64) {
    let Some(mgr) = PlacementMgr::instance() else { return };
    if let Some(pre_actor) = added(hash) {
        WORLD.lock().unwrap().added.retain(|x| x.hash != hash);
        remove_added(mgr, pre_actor);
    } else if let Some(pre_actor) = mgr.find(hash) {
        // SAFETY: on the thread that runs the game's scripts.
        unsafe { mgr.take_out(pre_actor) };
        pre_actor_renderer::show(pre_actor.0, false);
        pre_actor.delete_actor();
    }
}

/// Removes a PreActor that was added: the game lets go of it with its actor, if it has one or had.
fn remove_added(mgr: PlacementMgr, pre_actor: PreActor) {
    if pre_actor.ever_had_actor() {
        pre_actor.delete_actor();
    } else {
        // SAFETY: on the thread that runs the game's scripts.
        unsafe { mgr.free(pre_actor) };
    }
}

/// Puts an entry of a loaded map file that was taken out back.
pub fn put_back(hash: u64) {
    edit(hash, |e| e.out = false);
    show(hash);
}

fn show(hash: u64) {
    let Some(mgr) = PlacementMgr::instance() else { return };
    let Some(pre_actor) = mgr.find(hash) else { return };
    // SAFETY: on the thread that runs the game's scripts; the PreActor was found among the live ones.
    unsafe {
        if pre_actor.clear_taken_out() {
            mgr.show(pre_actor);
            pre_actor_renderer::show(pre_actor.0, true);
        }
        mgr.ask_spawn(pre_actor);
    }
}

/// How far from its place an actor has wandered off (metres).
const WANDERED: f32 = 0.1;

/// Puts the actors that have wandered from where the map files place them back. Those that sleep stay: the game keeps
/// their places itself.
pub fn put_all_back() {
    let Some(mgr) = PlacementMgr::instance() else { return };
    let mut wandered = Vec::new();
    mgr.each(|p, _| {
        if let (Some(t), Some(at)) = (p.transform(), p.actor_position()) {
            let off = (0..3).map(|k| (at[k] - t.position[k]).powi(2)).sum::<f32>().sqrt();
            if off > WANDERED && freeze::awake(p.0) {
                wandered.push((p, t));
            }
        }
        false
    });
    for (p, t) in &wandered {
        p.set_transform(t);
        freeze::moved(p.0);
    }
    println!("[+] Editor: {} objects put back in their places", wandered.len());
}

/// Places an entry, now or once its map file is loaded.
pub fn place(hash: u64, to: &Transform) {
    edit(hash, |e| e.place = Some(*to));
    if let Some(pre_actor) = find(hash) {
        pre_actor.set_transform(to);
        freeze::moved(pre_actor.0);
    }
}

/// An entry was moved. Has it drawn where it is, should the world stand still.
pub fn moved(pre_actor: PreActor, hash: u64, to: &Transform) {
    edit(hash, |e| e.place = Some(*to));
    freeze::moved(pre_actor.0);
}

/// In place of the map files' loader's delegate that fills a PreActor in: the entry gets what the editor has made of it
/// first. On any of the game's threads.
#[cfg(nx_runtime)]
pub unsafe extern "C" fn load(delegate: u64, pre_actor: u64) {
    let Some(at) = AT.get() else { return };
    let entry = *((delegate + at.delegate_entry) as *const u64);
    let hash = *((entry + at.entry_hash) as *const u64);
    let (edit, copied) = {
        let w = WORLD.lock().unwrap();
        (w.edits.get(&hash).copied(), w.edits.values().any(|e| e.copy_of == Some(hash)))
    };
    let placed = *(*((delegate + at.delegate_placed) as *const u64) as *const [f32; 12]);
    if let Some(t) = edit.and_then(|e| e.place).and_then(|t| t.relative_to(&placed)) {
        *((entry + at.entry_position) as *mut [f32; 3]) = t.position;
        *((entry + at.entry_rotation) as *mut [f32; 3]) = t.rotation;
        *((entry + at.entry_scale) as *mut [f32; 3]) = t.scale;
    }
    let base = crate::guest::loader::main_base();
    crate::guest::call(base + at.fill_in, &[delegate, pre_actor]);
    if edit.is_some_and(|e| e.out) {
        PreActor(pre_actor).set_taken_out();
    }
    if edit.is_some() || copied {
        crate::profile::game_thread::post(move || loaded(hash));
    }
}

/// An entry that was changed, or copied, was loaded.
fn loaded(hash: u64) {
    let Some(mgr) = PlacementMgr::instance() else { return };
    // One added, and saved since.
    if let Some(pre_actor) = added(hash) {
        WORLD.lock().unwrap().added.retain(|x| x.hash != hash);
        remove_added(mgr, pre_actor);
    }
    let edits = WORLD.lock().unwrap().edits.clone();
    if edits.get(&hash).is_some_and(|e| e.out) {
        hide(hash);
    }
    copy(mgr, hash, &edits);
}

/// Adds the copies of an entry, and theirs.
fn copy(mgr: PlacementMgr, from: u64, edits: &BTreeMap<u64, Edit>) {
    for (&hash, edit) in edits.iter().filter(|(_, e)| e.copy_of == Some(from)) {
        if let (Some(place), false) = (edit.place, edit.out) {
            if added(hash).is_none() && mgr.find(hash).is_none() {
                make(from, hash, &place);
                copy(mgr, hash, edits);
            }
        }
    }
}

/// Each frame: removes the copies whose originals' map files have gone.
pub fn update() {
    let mut gone = Vec::new();
    WORLD.lock().unwrap().added.retain(|x| {
        let keep = x.lives() && x.from.hash() == Some(x.from_hash);
        if !keep && x.lives() {
            gone.push(x.pre_actor);
        }
        keep
    });
    let Some(mgr) = PlacementMgr::instance() else { return };
    for pre_actor in gone {
        remove_added(mgr, pre_actor);
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The loader's delegate: the entry it has read, and where its map file is placed (a 3x4 matrix, by rows).
    pub delegate_entry: u64,
    pub delegate_placed: u64,
    /// An entry: where it is, its angles and scale, and its hash.
    pub entry_position: u64,
    pub entry_rotation: u64,
    pub entry_scale: u64,
    pub entry_hash: u64,
    /// The delegate's own function, which `load` calls.
    pub fill_in: usize,
}

pub static AT: Given<At> = Given::new();
