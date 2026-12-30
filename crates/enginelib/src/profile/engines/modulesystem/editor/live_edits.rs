// Live edits: entries added to the world, taken out of it and put back, and moved, while the game runs, with the functions
// it spawns and removes them with itself (PlacementMgr). An entry added is in none of the loaded map files' groups of
// PreActors, so those added are kept here; and so is what was changed, for when the game loads a map file again: it keeps
// the files it has read a good while, so what was saved since is not in them. All on the game's main thread, but for what
// reads the lists and the loader's delegate.

use crate::profile::libs::sead::transform;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::profile::engines::modulesystem::engine::banc::banc_module::BancModule;
use crate::profile::libs::byaml::byml::{self, Byml};
use crate::profile::engines::modulesystem::editor::freeze;
use crate::profile::engines::modulesystem::engine::banc::banc_module::MapEntry;
use crate::profile::libs::sead::transform::{rotation_matrix, Transform};
use crate::profile::libs::byaml::iter::ByamlIter;
use crate::profile::engines::modulesystem::engine::banc::placement_mgr::PlacementMgr;
use crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor;
use crate::profile::engines::modulesystem::engine::banc::pre_actor_renderer;
use crate::profile::libs::phive::static_compound::StaticCompoundSet;
use crate::profile::given::Given;

/// An entry added: its PreActor and hash, and those of the entry it is a copy of.
#[derive(Clone, Copy)]
struct Added {
    pre_actor: PreActor,
    hash: u64,
    /// The entry it is a copy of, and its hash; none for one made from a type alone.
    from: Option<(PreActor, u64)>,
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
    /// Added here: no map section's static compound has its collision.
    added: bool,
    /// The entry it is a copy of.
    copy_of: Option<u64>,
    /// Where the map file places it, once the editor has moved it.
    original: Option<Transform>,
    /// Where the map file the game last loaded it from places it: where its collision is when its section is loaded.
    filed: Option<Transform>,
}

/// The name and document an entry made from a type points into (as a map file's entries point into the loaded file), kept
/// until the game has let go of its PreActor.
struct Held {
    pre_actor: PreActor,
    hash: u64,
    _name: std::ffi::CString,
    _document: Vec<u8>,
}

struct World {
    added: Vec<Added>,
    held: Vec<Held>,
    /// What was changed, by the entries' hashes.
    edits: BTreeMap<u64, Edit>,
}

static WORLD: Mutex<World> = Mutex::new(World { added: Vec::new(), held: Vec::new(), edits: BTreeMap::new() });

// Hooks: the map files' loader's delegate that fills a PreActor in (its function in the delegate's vtable)
// now first gives the entry what the editor made of it (load).

/// Sets this up for the game, before its code runs: the map files' loader's delegate that fills a PreActor in (its function
/// at main + `fill_in_slot`) calls `load` first.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, fill_in_slot: usize, at: At) {
    FILL_IN.store(mem_space.make_hle_trampoline(crate::hle!(fill_in(_, _))) as usize, Ordering::Relaxed);
    if let Some(new) = &at.new {
        let nothing = mem_space.make_hle_trampoline(crate::hle!(fill_in_nothing(_, _, _, _))) as usize;
        let vtable: &'static [usize; 1] = Box::leak(Box::new([nothing]));
        // A delegate (an object that is its vtable's address) whose only method does nothing.
        NOTHING.store(Box::leak(Box::new([vtable.as_ptr() as usize])).as_ptr() as usize, Ordering::Relaxed);
        NEW_VTABLE.store(base + new.vtable, Ordering::Relaxed);
    }
    let fill_in = at.fill_in;
    AT.give(at);
    match crate::guest::hook::Override::new(base, mem_space, fill_in_slot, fill_in, crate::hle!(load(_, _))) {
        Ok(o) => o.set(true),
        Err(e) => println!("[!] Placing: main+{fill_in_slot:#x}: {e} (not the loader's)"),
    }
    crate::profile::game_thread::each_frame(update);
    crate::profile::game_thread::between_frames(carry_collision);
    crate::profile::game_thread::between_frames(crate::profile::engines::modulesystem::engine::physics::nav_obstacles::update);
}

/// A loaded section (its set, and where its file is in memory) whose collision the entry `hash` was carried in.
static CARRIED: Mutex<Vec<(u64, u64, u64)>> = Mutex::new(Vec::new());

/// Whether the collision of `entry` is in the loaded section `set`: its instances (to be carried), none (the file has no
/// records of it), or not yet (the section's bodies are made after the set is).
enum Collision {
    Instances,
    None,
    NotYet,
}

fn collision_of(set: StaticCompoundSet, entry: u64) -> Collision {
    if !set.entry_instances(entry).is_empty() {
        Collision::Instances
    } else if set.file().and_then(|f| f.record_count(entry)) == Some(0) {
        Collision::None
    } else {
        Collision::NotYet
    }
}

/// The entry's collision stands where the entry was put, in the section the game has loaded now: it was moved there.
fn carried_in_loaded_sections(pre_actor: PreActor, hash: u64) {
    let Some((set, entry)) = pre_actor.static_compound().and_then(StaticCompoundSet::of) else { return };
    let Some((base, _)) = set.loaded_file() else { return };
    if !matches!(collision_of(set, entry), Collision::NotYet) {
        let key = (set.0, base, hash);
        let mut done = CARRIED.lock().unwrap();
        if !done.contains(&key) {
            done.push(key);
        }
    }
}

/// Each frame, between two: in each section the game has loaded since an entry was moved, its collision is carried from where
/// the file has it to where the entry is (once for each load of the section). A section loaded again has its instances at the
/// file's place, whatever they were before.
fn carry_collision() {
    let edits: BTreeMap<u64, Edit> = WORLD.lock().unwrap().edits.iter().map(|(&h, &e)| (h, e)).collect();
    if edits.is_empty() {
        CARRIED.lock().unwrap().clear();
        return;
    }
    let loaded: Vec<(u64, u64)> = StaticCompoundSet::all().into_iter().filter_map(|(set, _)| Some((set.0, set.loaded_file()?.0))).collect();
    CARRIED.lock().unwrap().retain(|(set, base, _)| loaded.contains(&(*set, *base)));
    // Nothing to do while the edits and the loaded sets stand as they were at the last pass that left nothing waiting.
    static SEEN: Mutex<Option<(u64, Vec<(u64, u64)>)>> = Mutex::new(None);
    let now = (epoch(), loaded.clone());
    if SEEN.lock().unwrap().as_ref() == Some(&now) {
        return;
    }
    let mut waiting = false;
    for (hash, from) in edits.iter().filter(|(_, e)| !e.out).filter_map(|(&h, e)| Some((h, e.filed.or(e.original)?))) {
        let Some((pre_actor, (position, rotation, _))) = find(hash).and_then(|p| Some((p, p.matrices()?))) else { continue };
        let Some((set, entry)) = pre_actor.static_compound().and_then(StaticCompoundSet::of) else { continue };
        let Some(&(_, base)) = loaded.iter().find(|(s, _)| *s == set.0) else { continue };
        if CARRIED.lock().unwrap().contains(&(set.0, base, hash)) {
            continue;
        }
        match collision_of(set, entry) {
            Collision::NotYet => {
                waiting = true;
                continue;
            }
            Collision::None => {}
            Collision::Instances => pre_actor.carry_static_compound_from((from.position, rotation_matrix(from.rotation)), (position, rotation)),
        }
        CARRIED.lock().unwrap().push((set.0, base, hash));
    }
    *SEEN.lock().unwrap() = (!waiting).then_some(now);
}

/// The entries of `places` were saved where given, and the running game has the files (but for `missing`, RomFS paths): their
/// collision is there when their section is loaded from now on.
pub fn saved(places: impl Iterator<Item = (u64, Transform)>, missing: &[String]) {
    for (hash, place) in places {
        let file = find(hash).and_then(|p| StaticCompoundSet::of(p.static_compound()?)?.0.path());
        if !file.is_some_and(|f| missing.iter().any(|m| m == crate::horizon::fs::mod_writer::game_path(&f))) {
            edit(hash, |e| e.filed = Some(place));
        }
    }
}

/// The PreActor added as the entry `hash`.
pub fn added(hash: u64) -> Option<PreActor> {
    WORLD.lock().unwrap().added.iter().find(|a| a.hash == hash && a.lives()).map(|a| a.pre_actor)
}

/// The PreActor added whose actor is `actor`. It is in no map file's group, where the PreActors of loaded files are.
pub fn added_with(actor: u64) -> Option<PreActor> {
    WORLD.lock().unwrap().added.iter().find(|a| a.lives() && a.pre_actor.actor() == Some(actor)).map(|a| a.pre_actor)
}

/// The entries of loaded map files that the editor moved from where the map files place them, and those it added (not those
/// taken out): the PreActor, its hash and where it is.
pub fn displaced() -> Vec<(PreActor, u64)> {
    let edits: Vec<(u64, Edit)> = WORLD.lock().unwrap().edits.iter().filter(|(_, e)| !e.out).map(|(&h, &e)| (h, e)).collect();
    edits
        .into_iter()
        .filter_map(|(hash, e)| {
            let p = find(hash)?;
            let now = p.transform()?;
            let differs = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).any(|(a, b)| (a - b).abs() > f32::EPSILON.sqrt());
            let moved = e.original.is_some_and(|o| differs(o.position, now.position) || differs(o.rotation, now.rotation));
            (e.added || moved).then_some((p, hash))
        })
        .collect()
}

/// The PreActors added.
pub fn all() -> Vec<PreActor> {
    WORLD.lock().unwrap().added.iter().filter(|a| a.lives()).map(|a| a.pre_actor).collect()
}

/// The PreActor of an entry of a loaded map file, or one added.
pub fn find(hash: u64) -> Option<PreActor> {
    added(hash).or_else(|| PlacementMgr::instance()?.find(hash))
}

/// Counts the changes to which entries are moved or added, and the loads of the entries that were changed.
static EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn epoch() -> u64 {
    EPOCH.load(Ordering::Relaxed)
}

fn edit(hash: u64, change: impl FnOnce(&mut Edit)) {
    EPOCH.fetch_add(1, Ordering::Relaxed);
    change(WORLD.lock().unwrap().edits.entry(hash).or_default());
}

/// Adds the entry `hash`, a copy of the entry `from_hash`.
pub fn add(from_hash: u64, hash: u64, t: &Transform) {
    edit(hash, |e| *e = Edit { place: Some(*t), out: false, added: true, copy_of: Some(from_hash), original: None, filed: None });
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
        Some(pre_actor) => {
            EPOCH.fetch_add(1, Ordering::Relaxed);
            WORLD.lock().unwrap().added.push(Added { pre_actor, hash, from: Some((from, from_hash)) });
        }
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
    p.make_own_bodies();
    p.make_actor();
}

/// The game's vtable of the map loader's delegate (its method 0 is the one `load` stands in for), and a delegate whose only
/// method does nothing.
static NEW_VTABLE: AtomicUsize = AtomicUsize::new(0);
static NOTHING: AtomicUsize = AtomicUsize::new(0);

/// What the loader's fill-in calls last with the PreActor: an entry made here has nothing more to be given.
unsafe extern "C" fn fill_in_nothing(_this: u64, _pre_actor: u64, _arg: u64, _extra: u32) {}

/// Adds an entry of the type `type_name` as the map loader adds one it has read: its own delegate fills the PreActor in from
/// an entry record (place, hash, name, and the Dynamic and Phive nodes of the entry's document). `fields` are the entry's
/// fields besides its name, hash and place.
pub fn add_new(type_name: &str, hash: u64, t: &Transform, fields: &BTreeMap<String, Byml>) {
    edit(hash, |e| *e = Edit { place: Some(*t), out: false, added: true, copy_of: None, original: None, filed: None });
    let Some(mgr) = PlacementMgr::instance() else { return };
    if mgr.find(hash).is_some() {
        // Saved since, and loaded from its map file.
        return show(hash);
    }
    if added(hash).is_some() {
        return;
    }
    let (vtable, nothing) = (NEW_VTABLE.load(Ordering::Relaxed), NOTHING.load(Ordering::Relaxed));
    let Some((at, new)) = AT.get().and_then(|at| Some((at, at.new.as_ref()?))).filter(|_| vtable != 0 && nothing != 0) else { return };
    let Ok(name) = std::ffi::CString::new(type_name) else { return };
    let mut entry_fields = fields.clone();
    entry_fields.insert("Gyaml".to_string(), Byml::String(type_name.to_string()));
    entry_fields.insert("Hash".to_string(), Byml::U64(hash));
    let document = byml::write(&Byml::Dict(entry_fields));
    let node = |key: &str| {
        let iter = ByamlIter::new(&document).ok()?.try_get_iter_by_key(key).ok()??;
        Some((iter.node() as u32, iter.get_type().ok()?))
    };
    // The record the loader's parser makes of an entry, and the delegate that fills a PreActor in from it.
    let mut entry = vec![0u8; new.entry_size];
    let mut init = vec![0u8; new.delegate_size];
    let put = |buf: &mut Vec<u8>, offset: u64, bytes: &[u8]| buf[offset as usize..offset as usize + bytes.len()].copy_from_slice(bytes);
    for (offset, values) in [(at.entry_position, t.position), (at.entry_rotation, t.rotation), (at.entry_scale, t.scale)] {
        put(&mut entry, offset, &values.map(f32::to_le_bytes).concat());
    }
    put(&mut entry, new.entry_name, &(name.as_ptr() as u64).to_le_bytes());
    put(&mut entry, at.entry_hash, &hash.to_le_bytes());
    for (offset, key) in [(new.entry_dynamic, "Dynamic"), (new.entry_phive, "Phive")] {
        // A node as the parser keeps one: the document, the node's offset in it and its type; all zero for an entry without it.
        if let Some((at_node, ty)) = node(key) {
            put(&mut entry, offset, &(document.as_ptr() as u64).to_le_bytes());
            put(&mut entry, offset + 8, &at_node.to_le_bytes());
            put(&mut entry, offset + 12, &[ty]);
        }
    }
    put(&mut entry, new.entry_read_well, &[1]);
    let placed = transform::IDENTITY;
    put(&mut init, 0, &(vtable as u64).to_le_bytes());
    put(&mut init, new.delegate_next, &(nothing as u64).to_le_bytes());
    put(&mut init, at.delegate_entry, &(entry.as_ptr() as u64).to_le_bytes());
    put(&mut init, at.delegate_placed, &(placed.as_ptr() as u64).to_le_bytes());
    // SAFETY: the game's functions and its live objects, on the thread that runs its scripts; `init`, `entry` and `placed`
    // outlive the call.
    match unsafe { mgr.add(name.as_ptr() as u64, init.as_ptr() as u64) } {
        Some(pre_actor) => {
            EPOCH.fetch_add(1, Ordering::Relaxed);
            let mut w = WORLD.lock().unwrap();
            w.added.push(Added { pre_actor, hash, from: None });
            // The heap blocks do not move with the vectors / CString: the pointers handed over stay valid.
            w.held.push(Held { pre_actor, hash, _name: name, _document: document });
        }
        None => println!("[!] Editor: the game would not make an entry of {type_name}"),
    }
}

/// The map file a new entry at `position` goes to: the Dynamic file of the map grid area it is in, as the map module has it loaded.
pub fn map_file_near(position: [f32; 3]) -> Result<MapEntry, String> {
    let Some(banc) = BancModule::instance() else {
        return Err("no map file is loaded".to_string());
    };
    let new = AT.get().and_then(|a| a.new.as_ref()).ok_or("the map grid is not known for this version")?;
    let system = map_system(new).ok_or("the game's map system is not there")?;
    let area = area_at(system + new.grid, position).ok_or("the place is outside the map grid")?;
    // The map system names its field (the folder of its map files); actors are in an area's Dynamic file (scenery in its
    // Static one), which the map module has a record of while it is loaded.
    let field = crate::profile::libs::phive::static_compound::field().ok_or("the map system's field is not known")?;
    banc.map_file(&format!("{field}/{area}_Dynamic")).ok_or_else(|| format!("{area}'s Dynamic map file is not loaded"))
}

/// The game's map system: the object the system registry (the global at main + `systems`, which
/// points at the registry's owner) keeps at its entry for it, found as the game finds it (`system_of`, which checks the
/// calling thread and the entry's type). On the game's thread.
fn map_system(new: &NewAt) -> Option<u64> {
    let main = crate::guest::loader::main_base() as u64;
    let owner = crate::guest::memory::read_u64(crate::guest::memory::read_u64(main + new.systems)?)?;
    // SAFETY: the game's getter, with its live registry owner.
    let system = unsafe { crate::guest::call((main + new.system_of) as usize, &[owner]) };
    (system != 0).then_some(system)
}

/// The map grid's area containing `position`, named as the game names it ("H-4": column from 'A', row from '1'), from
/// the grid at `grid`: origin x / z, cell size x / z, cell count x / z (i32 each), as the map system maps places
/// to the areas it loads (TotK 1.1.2 main+0xab32b8 does it inline while it loads, unloads or queries the areas around a
/// place, at half-cell resolution, so there is no function of the game's that returns the name).
fn area_at(grid: u64, position: [f32; 3]) -> Option<String> {
    let at = |i: u64| crate::guest::memory::read_u32(grid + 4 * i).map(|v| v as i32);
    let (ox, oz, sx, sz, nx, nz) = (at(0)?, at(1)?, at(2)?, at(3)?, at(4)?, at(5)?);
    if sx <= 0 || sz <= 0 {
        return None;
    }
    let cx = ((position[0] - ox as f32) / sx as f32).floor() as i32;
    let cz = ((position[2] - oz as f32) / sz as f32).floor() as i32;
    ((0..nx).contains(&cx) && (0..nz).contains(&cz)).then(|| format!("{}-{}", (b'A' + cx as u8) as char, (b'1' + cz as u8) as char))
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
    match find(hash) {
        Some(pre_actor) => {
            let was = pre_actor.transform();
            pre_actor.set_transform(to);
            moved(pre_actor, hash, to, was);
        }
        None => edit(hash, |e| e.place = Some(*to)),
    }
}

/// An entry was moved from `was`. Has it drawn where it is, should the world stand still.
pub fn moved(pre_actor: PreActor, hash: u64, to: &Transform, was: Option<Transform>) {
    edit(hash, |e| {
        e.place = Some(*to);
        e.original = e.original.or(was);
    });
    carried_in_loaded_sections(pre_actor, hash);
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
    if edit.is_some_and(|e| e.place.is_some()) {
        // Where the file has it, before this overrides it.
        let file = Transform {
            position: *((entry + at.entry_position) as *const [f32; 3]),
            rotation: *((entry + at.entry_rotation) as *const [f32; 3]),
            scale: *((entry + at.entry_scale) as *const [f32; 3]),
        };
        let filed = file.in_world(&placed);
        self::edit(hash, |e| {
            e.original = e.original.or(Some(filed));
            e.filed = Some(filed);
        });
    }
    if let Some(t) = edit.and_then(|e| e.place).and_then(|t| t.relative_to(&placed)) {
        *((entry + at.entry_position) as *mut [f32; 3]) = t.position;
        *((entry + at.entry_rotation) as *mut [f32; 3]) = t.rotation;
        *((entry + at.entry_scale) as *mut [f32; 3]) = t.scale;
    }
    let base = crate::guest::loader::main_base();
    crate::guest::call(base + at.fill_in, &[delegate, pre_actor]);
    if edit.is_some_and(|e| e.added) || PreActor::leaves_out_bodies() && super::saved_additions::contains(hash) {
        PreActor(pre_actor).make_own_bodies();
        PreActor(pre_actor).make_actor();
    }
    // One the editor adds (add_new: its last delegate is ours), not one the loader read: nothing more to do.
    let nothing = NOTHING.load(Ordering::Relaxed);
    if let Some(new) = at.new.as_ref().filter(|_| nothing != 0) {
        if *((delegate + new.delegate_next) as *const u64) == nothing as u64 {
            return;
        }
    }
    if edit.is_some_and(|e| e.out) {
        PreActor(pre_actor).set_taken_out();
    }
    if edit.is_some() || copied {
        crate::profile::game_thread::post(move || loaded(hash));
    }
}

/// An entry that was changed, or copied, was loaded.
fn loaded(hash: u64) {
    EPOCH.fetch_add(1, Ordering::Relaxed);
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

/// Each frame: removes the copies whose originals' map files have gone, and takes out again the entries taken out that the
/// game put back (its reset to as placed clears the mark).
pub fn update() {
    let out: Vec<u64> = WORLD.lock().unwrap().edits.iter().filter(|(_, e)| e.out).map(|(&h, _)| h).collect();
    if let Some(mgr) = PlacementMgr::instance() {
        for hash in out {
            if mgr.find(hash).is_some_and(|p| !p.is_taken_out()) {
                hide(hash);
            }
        }
    }
    WORLD.lock().unwrap().held.retain(|x| x.pre_actor.hash() == Some(x.hash) && x.pre_actor.in_use());
    let mut gone = Vec::new();
    WORLD.lock().unwrap().added.retain(|x| {
        let keep = x.lives() && x.from.is_none_or(|(p, h)| p.hash() == Some(h));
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
    /// What making an entry from a type alone needs, where the version's loader is known well enough.
    pub new: Option<NewAt>,
}

/// How the loader's delegate and entry record are laid out, for entries made here (offsets in each; the delegate's vtable
/// is main + `vtable`).
pub struct NewAt {
    pub vtable: usize,
    /// The delegate's size, and the delegate it calls last (a pointer to an object with a vtable).
    pub delegate_size: usize,
    pub delegate_next: u64,
    /// The record's size, its Gyaml name (a char*), the nodes of its Dynamic and Phive (document, offset, type) and the byte
    /// that says it was read well.
    pub entry_size: usize,
    pub entry_name: u64,
    pub entry_dynamic: u64,
    pub entry_phive: u64,
    pub entry_read_well: u64,
    /// The global (a pointer to a pointer) of the system registry's owner, and the game's getter of the map system from it.
    pub systems: u64,
    pub system_of: u64,
    /// The map grid in the map system: origin x / z, cell size x / z, cell count x / z (i32 each).
    pub grid: u64,
}

pub static AT: Given<At> = Given::new();

/// The placement an actor the game spawned at run time was made from (the same kind of PreActor or record a map entry's
/// actor has, pointed at by the actor), if it has one that is a placement: a position, a rotation with a determinant of 1
/// and a scale, all finite. On the game's thread.
pub fn runtime_placement(actor: u64) -> Option<PreActor> {
    let link = crate::profile::engines::modulesystem::engine::banc::pre_actor::PLACEMENT_AT.get()?.actor_pre_actor;
    let p = PreActor(crate::guest::memory::read_u64(actor + link).filter(|&p| p != 0)?);
    let (position, r, scale) = p.matrices()?;
    let det = r[0] * (r[4] * r[8] - r[5] * r[7]) - r[1] * (r[3] * r[8] - r[5] * r[6]) + r[2] * (r[3] * r[7] - r[4] * r[6]);
    let finite = position.iter().chain(&r).chain(&scale).all(|v| v.is_finite());
    (finite && (det - 1.0).abs() < 1e-3 && scale.iter().all(|&s| s != 0.0) && p.actor() == Some(actor)).then_some(p)
}

/// The selected runtime actor: where it is in the world (its own position and rotation, the placement's scale), the
/// frame its placement is given in (the world, or what it is attached to: world = frame * placement), and whether the
/// game set its placement back since the editor moved it (it is placed anew every frame: worn, carried, ...).
#[derive(Clone, Copy)]
pub struct RuntimePlaced {
    pub actor: u64,
    pub world: Transform,
    frame: ([f32; 9], [f32; 3]),
    pub set_by_game: bool,
    /// Attached to another: moved through the matrix placing it in what it hangs from instead of a placement.
    attached: bool,
}

/// An actor attached to another (held, worn, carried): the matrix placing it in what it hangs from (3x4 by rows: world =
/// what it hangs from * this), and where it is in the world now (3x4).
#[derive(Clone, Copy)]
pub struct Attached {
    pub offset: u64,
    pub world: [f32; 12],
}

/// A version's own ways of attaching (beyond the engine's ModelBind): what an actor is attached by, if anything.
pub static ATTACHED: Given<fn(u64) -> Option<Attached>> = Given::new();

/// What `actor` is attached by: the engine's ModelBind while it is bound, else the version's own.
fn attached(actor: u64) -> Option<Attached> {
    use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
    use crate::profile::engines::modulesystem::engine::component::model_bind;
    if let Some(offset) = model_bind::bound(actor).and_then(model_bind::offset) {
        let (p, r) = (Actor(actor).position()?, Actor(actor).rotation()?);
        let world = std::array::from_fn(|i| if i % 4 == 3 { p[i / 4] } else { r[i / 4 * 3 + i % 4] });
        return Some(Attached { offset, world });
    }
    ATTACHED.get()?(actor)
}

/// A 3x4 matrix of guest memory (by rows), if finite.
pub fn read34(at: u64) -> Option<[f32; 12]> {
    let mut m = [0.0f32; 12];
    for (k, v) in m.iter_mut().enumerate() {
        *v = crate::guest::memory::read_f32(at + 4 * k as u64)?;
    }
    m.iter().all(|v| v.is_finite()).then_some(m)
}

/// a * b, 3x4 affine by rows.
fn mul34(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] {
    std::array::from_fn(|i| {
        let (r, c) = (i / 4, i % 4);
        (0..3).map(|k| a[r * 4 + k] * b[k * 4 + c]).sum::<f32>() + if c == 3 { a[r * 4 + 3] } else { 0.0 }
    })
}

/// The inverse of a 3x4 affine matrix (None if singular).
fn inverse34(m: &[f32; 12]) -> Option<[f32; 12]> {
    let a = [m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]];
    let det = a[0] * (a[4] * a[8] - a[5] * a[7]) - a[1] * (a[3] * a[8] - a[5] * a[6]) + a[2] * (a[3] * a[7] - a[4] * a[6]);
    if det.abs() < f32::EPSILON {
        return None;
    }
    let inv = [
        (a[4] * a[8] - a[5] * a[7]) / det,
        (a[2] * a[7] - a[1] * a[8]) / det,
        (a[1] * a[5] - a[2] * a[4]) / det,
        (a[5] * a[6] - a[3] * a[8]) / det,
        (a[0] * a[8] - a[2] * a[6]) / det,
        (a[2] * a[3] - a[0] * a[5]) / det,
        (a[3] * a[7] - a[4] * a[6]) / det,
        (a[1] * a[6] - a[0] * a[7]) / det,
        (a[0] * a[4] - a[1] * a[3]) / det,
    ];
    let t = [m[3], m[7], m[11]];
    let it: [f32; 3] = std::array::from_fn(|r| -(0..3).map(|k| inv[r * 3 + k] * t[k]).sum::<f32>());
    Some([inv[0], inv[1], inv[2], it[0], inv[3], inv[4], inv[5], it[1], inv[6], inv[7], inv[8], it[2]])
}

/// A transform as a 3x4 matrix by rows (rotation times scale per axis, then the position).
fn matrix_of(t: &Transform) -> [f32; 12] {
    let r = rotation_matrix(t.rotation);
    std::array::from_fn(|i| {
        let (row, c) = (i / 4, i % 4);
        if c == 3 { t.position[row] } else { r[row * 3 + c] * t.scale[c] }
    })
}

/// A 3x4 matrix as a transform (scale from the columns' lengths).
fn transform_of(m: &[f32; 12]) -> Transform {
    let scale: [f32; 3] = std::array::from_fn(|c| (0..3).map(|r| m[r * 4 + c] * m[r * 4 + c]).sum::<f32>().sqrt());
    let rot: [f32; 9] = std::array::from_fn(|i| m[(i / 3) * 4 + i % 3] / scale[i % 3].max(f32::MIN_POSITIVE));
    Transform { position: [m[3], m[7], m[11]], rotation: transform::rotation_angles(rot), scale }
}

/// The offset the editor last wrote for the selected attached actor, and the world place it was written for.
static ATTACHED_WRITTEN: Mutex<Option<(u64, [f32; 12], [f32; 12])>> = Mutex::new(None);

static RUNTIME_PLACED: Mutex<Option<RuntimePlaced>> = Mutex::new(None);
/// The placement the editor last wrote for the selected runtime actor.
static RUNTIME_WRITTEN: Mutex<Option<(u64, [f32; 3])>> = Mutex::new(None);

fn mul(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
    std::array::from_fn(|k| (0..3).map(|j| a[k / 3 * 3 + j] * b[j * 3 + k % 3]).sum())
}

fn transposed(a: &[f32; 9]) -> [f32; 9] {
    std::array::from_fn(|k| a[k % 3 * 3 + k / 3])
}

fn apply(m: &[f32; 9], v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| (0..3).map(|j| m[k * 3 + j] * v[j]).sum())
}

/// Each frame, on the game's thread: the selected runtime actor.
pub fn track_runtime(actor: Option<u64>) {
    use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
    // Attached: where it is in the world, moved through its offset.
    if let Some((a, at)) = actor.and_then(|a| Some((a, attached(a)?))) {
        let written = ATTACHED_WRITTEN.lock().unwrap().filter(|x| x.0 == a).map(|x| x.1);
        let set_by_game = written.zip(read34(at.offset)).is_some_and(|(x, o)| x.iter().zip(&o).any(|(p, q)| (p - q).abs() > 1e-4));
        let now = RuntimePlaced { actor: a, world: transform_of(&at.world), frame: ([0.0; 9], [0.0; 3]), set_by_game, attached: true };
        let mut placed = RUNTIME_PLACED.lock().unwrap();
        let was = placed.filter(|p| p.actor == a).is_some_and(|p| p.set_by_game);
        *placed = Some(RuntimePlaced { set_by_game: now.set_by_game || was, ..now });
        return;
    }
    let now = actor.and_then(|a| {
        let p = runtime_placement(a)?;
        let (local_position, local_rotation, scale) = p.matrices()?;
        let (position, rotation) = (Actor(a).position()?, Actor(a).rotation()?);
        // Only a rotation (finite, determinant 1) and a finite position: else no handles.
        let r = &rotation;
        let det = r[0] * (r[4] * r[8] - r[5] * r[7]) - r[1] * (r[3] * r[8] - r[5] * r[6]) + r[2] * (r[3] * r[7] - r[4] * r[6]);
        if !(det - 1.0).abs().lt(&1e-3) || !position.iter().chain(r).all(|v| v.is_finite()) {
            return None;
        }
        // The frame: rotation R = W * L^T, origin t = w - R * l (rotations without scale).
        let r = mul(&rotation, &transposed(&local_rotation));
        let turned = apply(&r, local_position);
        let t = std::array::from_fn(|k| position[k] - turned[k]);
        let written = RUNTIME_WRITTEN.lock().unwrap().filter(|w| w.0 == a).map(|w| w.1);
        let set_by_game = written.is_some_and(|w| (0..3).any(|k| (w[k] - local_position[k]).abs() > 1e-3));
        Some(RuntimePlaced {
            actor: a,
            world: Transform { position, rotation: transform::rotation_angles(rotation), scale },
            frame: (r, t),
            set_by_game,
            attached: false,
        })
    });
    // Once the game has set it back, that stays known while it is selected.
    let mut placed = RUNTIME_PLACED.lock().unwrap();
    let was = placed.filter(|p| Some(p.actor) == actor).is_some_and(|p| p.set_by_game);
    *placed = now.map(|mut n| {
        n.set_by_game |= was;
        n
    });
}

pub fn runtime_placed(actor: u64) -> Option<RuntimePlaced> {
    RUNTIME_PLACED.lock().unwrap().filter(|r| r.actor == actor)
}

/// Moves a runtime actor to `to` in the world: its placement in its own frame, then the actor takes it again, as a
/// moved map entry's does. Not kept: it has no map entry. On the game's thread.
pub fn place_runtime(actor: u64, to: &Transform) {
    // Attached: world = what it hangs from * offset, so the offset that puts it at `to` is offset * world^-1 * to.
    if runtime_placed(actor).is_some_and(|p| p.attached) {
        let Some(at) = attached(actor) else { return };
        let Some(offset) = read34(at.offset) else { return };
        // The world place follows the offset a frame later: while the offset is still the one written, it is the place
        // it was written for, not the one drawn last.
        let written = ATTACHED_WRITTEN.lock().unwrap().filter(|w| w.0 == actor && w.1 == offset).map(|w| w.2);
        let Some(back) = inverse34(&written.unwrap_or(at.world)) else { return };
        let target = matrix_of(to);
        let new = mul34(&mul34(&offset, &back), &target);
        for (k, v) in new.iter().enumerate() {
            crate::guest::memory::write_u32(at.offset + 4 * k as u64, v.to_bits());
        }
        *ATTACHED_WRITTEN.lock().unwrap() = Some((actor, new, target));
        return;
    }
    let (Some(p), Some(placed)) = (runtime_placement(actor), runtime_placed(actor)) else { return };
    let (r, t) = placed.frame;
    let back = transposed(&r);
    let local_position = apply(&back, std::array::from_fn(|k| to.position[k] - t[k]));
    let local_rotation = mul(&back, &rotation_matrix(to.rotation));
    let local = Transform { position: local_position, rotation: transform::rotation_angles(local_rotation), scale: to.scale };
    p.set_transform(&local);
    freeze::moved(p.0);
    *RUNTIME_WRITTEN.lock().unwrap() = Some((actor, local_position));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_offset_puts_an_attached_actor_where_asked() {
        let parent = matrix_of(&Transform { position: [3.0, 1.5, -2.0], rotation: [0.3, -0.8, 0.2], scale: [1.0; 3] });
        let offset = matrix_of(&Transform { position: [0.0, 0.2, 0.05], rotation: [0.0, 0.4, 0.0], scale: [1.0; 3] });
        let world = mul34(&parent, &offset);
        let to = Transform { position: [3.5, 2.0, -1.0], rotation: [0.1, 0.2, 0.3], scale: [1.0; 3] };
        let new = mul34(&mul34(&offset, &inverse34(&world).unwrap()), &matrix_of(&to));
        let got = mul34(&parent, &new);
        let want = matrix_of(&to);
        assert!(got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-4), "{got:?} vs {want:?}");
    }
}
