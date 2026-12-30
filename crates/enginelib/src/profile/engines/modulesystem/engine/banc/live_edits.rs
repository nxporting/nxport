// Live edits: entries added to the world, taken out of it and put back, and moved, while the game runs, with the functions
// it spawns and removes them with itself (PlacementMgr). An entry added is in none of the loaded map files' groups of
// PreActors, so those added are kept here; and so is what was changed, for when the game loads a map file again: it keeps
// the files it has read a good while, so what was saved since is not in them. All on the game's main thread, but for what
// reads the lists and the loader's delegate.

use crate::profile::libs::sead::transform;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::profile::libs::byaml::byml::{self, Byml};
use crate::profile::libs::sead::transform::{rotation_matrix, Transform};
use crate::profile::libs::byaml::iter::ByamlIter;
use crate::profile::engines::modulesystem::engine::banc::banc_module::BancModule;
use crate::profile::engines::modulesystem::engine::banc::map_file::Fields;
use crate::profile::engines::modulesystem::engine::banc::placement_mgr::PlacementMgr;
use crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor;
use crate::profile::engines::modulesystem::engine::banc::pre_actor_renderer;
use crate::profile::libs::phive::static_compound::StaticCompoundSet;
use crate::profile::given::Given;
use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
use crate::profile::engines::modulesystem::engine::system::map_edit_pause;

/// An entry added: its PreActor and hash, and those of the entry it is a copy of.
#[derive(Clone, Copy)]
struct Added {
    pre_actor: PreActor,
    hash: u64,
    /// The entry it is a copy of, and its hash; none for one made from a type alone.
    from: Option<(PreActor, u64)>,
    /// It was added in its map file's group.
    grouped: bool,
}

impl Added {
    /// Whether it is there still: one of a map file's group goes with the file, one of none with its actor (broken, eaten,
    /// far away, ...).
    fn lives(&self) -> bool {
        self.pre_actor.hash() == Some(self.hash) && (!self.is_loose() || self.pre_actor.in_use())
    }

    /// Whether it is in no map file's group.
    fn is_loose(&self) -> bool {
        !self.grouped
    }
}

/// Where the editor puts an entry: in the world, or in its map file, while the file is not loaded and where it is placed is
/// not known.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub at: Transform,
    pub in_file: bool,
}

impl Place {
    /// In the world: the file of the entry `hash` is loaded.
    fn in_world(self, hash: u64) -> Option<Transform> {
        if !self.in_file {
            return Some(self.at);
        }
        Some(self.at.in_world(&BancModule::instance()?.map_entry(hash)?.placed))
    }
}

/// What an entry the map files loaded do not have is made from.
#[derive(Clone, PartialEq, Debug)]
pub enum Made {
    /// The entry of this hash.
    CopyOf(u64),
    /// Its actor type alone.
    New(String),
}

/// An entry as the editor's document has it.
#[derive(Clone)]
pub struct Shown {
    pub exists: bool,
    pub place: Place,
    /// It is, or was saved, elsewhere than the map files loaded have it.
    pub moved: bool,
    pub made: Option<Made>,
    /// The map file (a RomFS path) it is in, where known.
    pub file: Option<String>,
    /// A new one's fields besides its name, hash and place.
    pub fields: Fields,
}

/// What is known of an entry the document has changed.
#[derive(Clone, Default)]
struct Edit {
    /// Where it is instead of where a map file has it.
    place: Option<Place>,
    out: bool,
    /// What it is made from: no map section's static compound has its collision.
    made: Option<Made>,
    /// The map file it is in, and a new one's fields.
    file: Option<String>,
    fields: Fields,
    /// It is to be added once its file's entries are placed.
    waits: bool,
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
    let edits: BTreeMap<u64, Edit> = WORLD.lock().unwrap().edits.clone();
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

/// The PreActor added whose actor is `actor`.
pub fn added_with(actor: u64) -> Option<PreActor> {
    WORLD.lock().unwrap().added.iter().find(|a| a.lives() && a.pre_actor.actor() == Some(actor)).map(|a| a.pre_actor)
}

/// The entries of loaded map files that the editor moved from where the map files place them, and those it added (not those
/// taken out): the PreActor, its hash and where it is.
pub fn displaced() -> Vec<(PreActor, u64)> {
    let edits: Vec<(u64, Edit)> = WORLD.lock().unwrap().edits.iter().filter(|(_, e)| !e.out).map(|(&h, e)| (h, e.clone())).collect();
    edits
        .into_iter()
        .filter_map(|(hash, e)| {
            let p = find(hash)?;
            let now = p.transform()?;
            let differs = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).any(|(a, b)| (a - b).abs() > f32::EPSILON.sqrt());
            let moved = e.original.is_some_and(|o| differs(o.position, now.position) || differs(o.rotation, now.rotation));
            (e.made.is_some() || moved).then_some((p, hash))
        })
        .collect()
}

/// The PreActors added in no map file's group, where the PlacementMgr's lists miss them.
pub fn all() -> Vec<PreActor> {
    WORLD.lock().unwrap().added.iter().filter(|a| a.is_loose() && a.lives()).map(|a| a.pre_actor).collect()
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

/// Has the game show the entry `hash` as the document has it, now or once its map file is loaded. `id` is the PreActor the
/// editor knows it by.
pub fn show(id: u64, hash: u64, to: Shown) {
    edit(hash, |e| {
        e.out = !to.exists;
        e.made = to.made.clone();
        e.file = to.file.clone();
        e.fields = to.fields.clone();
        e.waits = false;
        if to.moved || to.made.is_some() || e.place.is_some() {
            e.place = Some(to.place);
        }
    });
    if !to.exists {
        return hide(hash);
    }
    match Some(PreActor(id)).filter(|p| is_entry(*p) && p.hash() == Some(hash)).or_else(|| find(hash)) {
        Some(pre_actor) => {
            put_back(pre_actor);
            place(pre_actor, hash, to.place);
        }
        None => make(hash),
    }
}

/// Whether `p` is a PreActor of a loaded map file, or one added; where the PlacementMgr keeps records, a record a live actor
/// was made from.
pub fn is_entry(p: PreActor) -> bool {
    match PlacementMgr::instance() {
        Some(mgr) => mgr.contains(p) || all().contains(&p),
        None => crate::profile::engines::modulesystem::engine::banc::placement_mgr::RECORD_AT.get().is_some() && p.actor().is_some(),
    }
}

/// Adds the entry `hash` that the map files loaded do not have; later, while its file's entries are being placed or the
/// file is not loaded.
fn make(hash: u64) {
    let Some(e) = WORLD.lock().unwrap().edits.get(&hash).cloned() else { return };
    let (Some(made), Some(place), false) = (e.made, e.place, e.out) else { return };
    let banc = BancModule::instance();
    let wait = |waits: bool| {
        if let Some(e) = WORLD.lock().unwrap().edits.get_mut(&hash) {
            e.waits = waits;
        }
    };
    match made {
        Made::CopyOf(from_hash) => {
            // Once its original is loaded, `loaded` asks again.
            let Some(from) = find(from_hash) else { return wait(false) };
            let group = from.group();
            if group.is_some_and(|g| !banc.is_some_and(|b| b.placed_all(g))) {
                return wait(true);
            }
            wait(false);
            make_copy(from, from_hash, group, hash, place);
        }
        Made::New(type_name) => {
            let group = banc.zip(e.file).and_then(|(b, file)| b.group_of(&file));
            wait(group.is_none());
            if group.is_some() {
                make_new(&type_name, group, hash, &place.at, &e.fields);
            }
        }
    }
}

fn make_copy(from: PreActor, from_hash: u64, group: Option<u32>, hash: u64, to: Place) {
    let Some(mgr) = PlacementMgr::instance() else { return };
    let (Some(name), Some(transform)) = (from.type_name_ptr(), to.in_world(from_hash)) else { return };
    let vtable = [FILL_IN.load(Ordering::Relaxed)];
    if vtable[0] == 0 {
        return;
    }
    if to.in_file {
        edit(hash, |e| e.place = Some(Place { at: transform, in_file: false }));
    }
    let init = FillIn { vtable: vtable.as_ptr(), from, hash, transform };
    // SAFETY: the game's functions and its live objects, on the thread that runs its scripts; `init` outlives the call.
    match unsafe { mgr.add(group, name, &raw const init as u64) } {
        Some(pre_actor) => {
            EPOCH.fetch_add(1, Ordering::Relaxed);
            WORLD.lock().unwrap().added.push(Added { pre_actor, hash, from: Some((from, from_hash)), grouped: pre_actor.group().is_some() });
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

/// Makes an entry of the type `type_name` as the map loader adds one it has read: its own delegate fills the PreActor in from
/// an entry record (place, hash, name, and the Dynamic and Phive nodes of the entry's document). `fields` are the entry's
/// fields besides its name, hash and place.
fn make_new(type_name: &str, group: Option<u32>, hash: u64, t: &Transform, fields: &Fields) {
    let Some(mgr) = PlacementMgr::instance() else { return };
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
    match unsafe { mgr.add(group, name.as_ptr() as u64, init.as_ptr() as u64) } {
        Some(pre_actor) => {
            EPOCH.fetch_add(1, Ordering::Relaxed);
            let mut w = WORLD.lock().unwrap();
            w.added.push(Added { pre_actor, hash, from: None, grouped: pre_actor.group().is_some() });
            // The heap blocks do not move with the vectors / CString: the pointers handed over stay valid.
            w.held.push(Held { pre_actor, hash, _name: name, _document: document });
        }
        None => println!("[!] Editor: the game would not make an entry of {type_name}"),
    }
}

/// Takes the entry `hash` out of the world.
fn hide(hash: u64) {
    let Some(mgr) = PlacementMgr::instance() else { return };
    if let Some(pre_actor) = added(hash).filter(|p| p.group().is_none()) {
        WORLD.lock().unwrap().added.retain(|x| x.hash != hash);
        remove_added(mgr, pre_actor);
    } else if let Some(pre_actor) = find(hash) {
        // SAFETY: on the thread that runs the game's scripts.
        unsafe { mgr.take_out(pre_actor) };
        pre_actor_renderer::show(pre_actor.0, false);
        pre_actor.delete_actor();
    }
}

/// Removes a PreActor that was added in no map file's group: the game lets go of it with its actor, if it has one or had.
fn remove_added(mgr: PlacementMgr, pre_actor: PreActor) {
    if pre_actor.ever_had_actor() {
        pre_actor.delete_actor();
    } else {
        // SAFETY: on the thread that runs the game's scripts.
        unsafe { mgr.free(pre_actor) };
    }
}

/// Puts an entry of a loaded map file back, if it was taken out.
fn put_back(pre_actor: PreActor) {
    let Some(mgr) = PlacementMgr::instance() else { return };
    // SAFETY: on the thread that runs the game's scripts; the PreActor was found among the live ones.
    unsafe {
        if pre_actor.clear_taken_out() {
            mgr.show(pre_actor);
            pre_actor_renderer::show(pre_actor.0, true);
            mgr.ask_spawn(pre_actor);
        }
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
            if off > WANDERED && p.actor().is_some_and(|a| Actor(a).is_awake()) {
                wandered.push((p, t));
            }
        }
        false
    });
    for (p, t) in &wandered {
        p.set_transform(t);
        map_edit_pause::moved(p.0);
    }
    println!("[+] Editor: {} objects put back in their places", wandered.len());
}

/// Moves an entry to `to`, and has it drawn there, should the world stand still.
fn place(pre_actor: PreActor, hash: u64, to: Place) {
    let Some(to) = to.in_world(hash) else { return };
    let was = pre_actor.transform();
    if was == Some(to) {
        return;
    }
    pre_actor.set_transform(&to);
    if let Some(mgr) = PlacementMgr::instance() {
        mgr.sort_by_place();
    }
    edit(hash, |e| {
        e.place = Some(Place { at: to, in_file: false });
        e.original = e.original.or(was);
    });
    carried_in_loaded_sections(pre_actor, hash);
    map_edit_pause::moved(pre_actor.0);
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
        (w.edits.get(&hash).cloned(), w.edits.values().any(|e| e.made == Some(Made::CopyOf(hash))))
    };
    let placed = *(*((delegate + at.delegate_placed) as *const u64) as *const [f32; 12]);
    if edit.as_ref().is_some_and(|e| e.place.is_some()) {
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
            if let Some(p) = e.place.as_mut().filter(|p| p.in_file) {
                *p = Place { at: p.at.in_world(&placed), in_file: false };
            }
        });
    }
    if let Some(t) = edit.as_ref().and_then(|e| e.place).and_then(|p| if p.in_file { Some(p.at) } else { p.at.relative_to(&placed) }) {
        *((entry + at.entry_position) as *mut [f32; 3]) = t.position;
        *((entry + at.entry_rotation) as *mut [f32; 3]) = t.rotation;
        *((entry + at.entry_scale) as *mut [f32; 3]) = t.scale;
    }
    let base = crate::guest::loader::main_base();
    crate::guest::call(base + at.fill_in, &[delegate, pre_actor]);
    if edit.as_ref().is_some_and(|e| e.made.is_some()) || PreActor::leaves_out_bodies() && super::saved_additions::contains(hash) {
        PreActor(pre_actor).make_own_bodies();
        PreActor(pre_actor).make_actor();
    }
    // One the editor adds (make_new: its last delegate is ours), not one the loader read: nothing more to do.
    let nothing = NOTHING.load(Ordering::Relaxed);
    if let Some(new) = at.new.as_ref().filter(|_| nothing != 0) {
        if *((delegate + new.delegate_next) as *const u64) == nothing as u64 {
            return;
        }
    }
    if edit.as_ref().is_some_and(|e| e.out) {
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
        if pre_actor.group().is_none() {
            remove_added(mgr, pre_actor);
        }
    }
    let edits = WORLD.lock().unwrap().edits.clone();
    if edits.get(&hash).is_some_and(|e| e.out) {
        hide(hash);
    }
    copy(mgr, hash, &edits);
}

/// Adds the copies of an entry, and theirs.
fn copy(mgr: PlacementMgr, from: u64, edits: &BTreeMap<u64, Edit>) {
    for (&hash, edit) in edits.iter().filter(|(_, e)| e.made == Some(Made::CopyOf(from))) {
        if edit.place.is_some() && !edit.out {
            if added(hash).is_none() && mgr.find(hash).is_none() {
                make(hash);
                copy(mgr, hash, edits);
            }
        }
    }
}

/// Each frame: adds the entries that waited for their map file, removes the loose copies whose originals' files have gone, and
/// takes out again the entries taken out that the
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
    let mut gone = Vec::new();
    {
        let World { added, held, edits } = &mut *WORLD.lock().unwrap();
        held.retain(|x| x.pre_actor.hash() == Some(x.hash) && (x.pre_actor.group().is_some() || x.pre_actor.in_use()));
        added.retain(|x| {
            let keep = x.lives() && (!x.is_loose() || x.from.is_none_or(|(p, h)| p.hash() == Some(h)));
            if !keep && x.lives() {
                gone.push(x.pre_actor);
            }
            // A new one's file has gone: it is added again with it.
            if let Some(e) = edits.get_mut(&x.hash).filter(|e| !keep && x.grouped && matches!(e.made, Some(Made::New(_)))) {
                e.waits = true;
            }
            keep
        });
    }
    let waiting: Vec<u64> = WORLD.lock().unwrap().edits.iter().filter(|(_, e)| e.waits).map(|(&h, _)| h).collect();
    waiting.into_iter().filter(|&h| find(h).is_none()).for_each(make);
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
}

pub static AT: Given<At> = Given::new();

