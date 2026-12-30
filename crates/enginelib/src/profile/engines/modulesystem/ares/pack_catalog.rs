// The packs' contents: every file each pack under Pack/ holds, by the path the game loads it by. The game binds a pack only
// while it loads what the pack is for (boot, a scene, an actor) and finds a file in the bound pack before the loose one;
// the editor lists them all, each pack loaded through the game's resource system and read with its archive's own
// methods, one pack a frame on the game's thread (TotK has some fifteen thousand), so the list fills in as it goes.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::horizon::fs::romfs;
use crate::profile::engines::modulesystem::ares::Handle;

/// Every pack's files read so far.
#[derive(Default)]
pub struct Catalog {
    /// The packs (RomFS paths, without ".zs").
    pub packs: Vec<String>,
    /// Each file's path, and the packs that hold it (indices into `packs`).
    pub files: BTreeMap<String, Vec<u32>>,
    /// Packs the game would not load as archives.
    pub unreadable: Vec<String>,
    /// How many packs there are to read in all.
    pub total: usize,
}

static CATALOG: Mutex<Catalog> = Mutex::new(Catalog { packs: Vec::new(), files: BTreeMap::new(), unreadable: Vec::new(), total: 0 });
/// The packs still to read (RomFS paths without ".zs"), and whether reading has started.
static TO_READ: Mutex<Vec<String>> = Mutex::new(Vec::new());
static STARTED: AtomicBool = AtomicBool::new(false);
/// Changes whenever the catalog does (for views built from it).
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The catalog as read so far, under its lock; starts reading it the first time.
pub fn with<R>(f: impl FnOnce(&Catalog) -> R) -> R {
    start();
    f(&CATALOG.lock().unwrap())
}

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Whether every pack has been read.
pub fn complete() -> bool {
    STARTED.load(Ordering::Relaxed) && TO_READ.lock().unwrap().is_empty()
}

/// Reads them all again (the project's packs changed).
pub fn reset() {
    if !complete() {
        return;
    }
    *CATALOG.lock().unwrap() = Catalog::default();
    STARTED.store(false, Ordering::Relaxed);
    start();
}

fn start() {
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut packs = Vec::new();
    let mut folders = vec!["Pack".to_string()];
    while let Some(folder) = folders.pop() {
        for e in romfs::listing(&folder).unwrap_or_default() {
            let path = format!("{folder}/{}", e.name);
            if e.kind.is_some_and(|k| k.0) {
                folders.push(path);
            } else if let Some(pack) = path.strip_suffix(".zs").filter(|p| p.ends_with(".pack")) {
                packs.push(pack.to_string());
            } else if path.ends_with(".pack") {
                packs.push(path);
            }
        }
    }
    // Those of the whole game first, before those of a scene or an actor, one folder down.
    packs.sort_by_cached_key(|p| (p.matches('/').count(), p.clone()));
    packs.dedup();
    CATALOG.lock().unwrap().total = packs.len();
    packs.reverse();
    *TO_READ.lock().unwrap() = packs;
    static HOOKED: AtomicBool = AtomicBool::new(false);
    if !HOOKED.swap(true, Ordering::Relaxed) {
        crate::profile::game_thread::each_frame(read_one);
    }
}

/// Each frame, on the game's thread: the next pack, through the game's resource system and its archive's methods.
fn read_one() {
    let Some(pack) = TO_READ.lock().unwrap().pop() else { return };
    let names: Option<Vec<String>> = Handle::load(&pack).and_then(|h| {
        let archive = h.archive()?;
        Some((0..archive.file_count()).filter_map(|i| archive.file_path(i)).collect())
    });
    let mut c = CATALOG.lock().unwrap();
    match names {
        Some(names) => {
            let index = c.packs.len() as u32;
            c.packs.push(pack);
            for name in names {
                c.files.entry(name).or_default().push(index);
            }
        }
        None => c.unreadable.push(pack),
    }
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// The file the game loads by `path` (no ".zs"): as the game loads it (a mod's over the game's), else from the first
/// pack the catalog has it in. On the game's thread.
pub fn read_file(path: &str) -> Option<Vec<u8>> {
    if let Some(h) = Handle::load(path) {
        return Some(h.data().to_vec());
    }
    let pack = with(|c| c.files.get(path).and_then(|p| p.first()).map(|&i| c.packs[i as usize].clone()))?;
    Some(Handle::load(&pack)?.archive()?.get_file(path)?.to_vec())
}

/// The first pack holding `path`, if read.
pub fn pack_of(path: &str) -> Option<String> {
    with(|c| c.files.get(path).and_then(|p| p.first()).map(|&i| c.packs[i as usize].clone()))
}
