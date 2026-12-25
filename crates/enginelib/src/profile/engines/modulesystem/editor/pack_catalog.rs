// The packs' contents: every file each pack under Pack/ holds, by the path the game loads it by. The game binds a pack only
// while it loads what the pack is for (boot, a scene, an actor) and finds a file in the bound pack before the loose one;
// the editor lists them all without binding any. Read on the host, on a thread of its own: packs are SARCs, compressed
// with zstd (in TotK with the pack dictionary in Pack/ZsDic.pack).

use std::collections::BTreeMap;
use std::io::Read;
use std::sync::{Arc, Mutex};

use crate::horizon::fs::romfs;

/// Every pack's files.
#[derive(Default)]
pub struct Catalog {
    /// The packs (RomFS paths, without ".zs").
    pub packs: Vec<String>,
    /// Each file's path, and the packs that hold it (indices into `packs`).
    pub files: BTreeMap<String, Vec<u32>>,
    /// Packs that could not be read (in a romfs.bin, or not a SARC once decompressed).
    pub unreadable: Vec<String>,
}

enum State {
    Idle,
    Reading,
    Read(Arc<Catalog>),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);

/// The catalog once read; starts reading it the first time. None while it is being read.
pub fn get() -> Option<Arc<Catalog>> {
    let mut s = STATE.lock().unwrap();
    match &*s {
        State::Read(c) => Some(c.clone()),
        State::Reading => None,
        State::Idle => {
            *s = State::Reading;
            std::thread::Builder::new()
                .name("editor-packs".into())
                .spawn(|| {
                    let c = Arc::new(read());
                    *STATE.lock().unwrap() = State::Read(c);
                })
                .ok();
            None
        }
    }
}

/// Reads it again next time (the project's packs changed).
pub fn reset() {
    let mut s = STATE.lock().unwrap();
    if matches!(*s, State::Read(_)) {
        *s = State::Idle;
    }
}

fn read() -> Catalog {
    let dictionaries = dictionaries();
    let mut c = Catalog::default();
    let mut folders = vec!["Pack".to_string()];
    while let Some(folder) = folders.pop() {
        for e in romfs::listing(&folder).unwrap_or_default() {
            let path = format!("{folder}/{}", e.name);
            if e.kind.is_some_and(|k| k.0) {
                folders.push(path);
                continue;
            }
            let Some(pack) = path.strip_suffix(".zs").filter(|p| p.ends_with(".pack")).or_else(|| path.ends_with(".pack").then_some(&path[..]))
            else {
                continue;
            };
            let names = load(&path, &dictionaries).and_then(|a| crate::profile::libs::sarc::files(&a).ok());
            let Some(names) = names else {
                c.unreadable.push(pack.to_string());
                continue;
            };
            let index = c.packs.len() as u32;
            c.packs.push(pack.to_string());
            for (name, _) in names {
                c.files.entry(name).or_default().push(index);
            }
        }
    }
    c
}

/// A RomFS file's bytes, decompressed if it ends in ".zs". Host folders only.
fn load(path: &str, dictionaries: &[Vec<u8>]) -> Option<Vec<u8>> {
    let host = romfs::romfs_path(path);
    let bytes = std::fs::read(&host).ok()?;
    if !path.ends_with(".zs") {
        return Some(bytes);
    }
    if let Ok(d) = zstd::stream::decode_all(bytes.as_slice()) {
        return Some(d);
    }
    dictionaries.iter().find_map(|dict| {
        let mut out = Vec::new();
        zstd::stream::Decoder::with_dictionary(bytes.as_slice(), dict).ok()?.read_to_end(&mut out).ok()?;
        Some(out)
    })
}

/// The dictionaries of Pack/ZsDic.pack, where the game has them (TotK); none elsewhere.
fn dictionaries() -> Vec<Vec<u8>> {
    let Some(archive) = load("Pack/ZsDic.pack.zs", &[]) else { return Vec::new() };
    crate::profile::libs::sarc::files(&archive).map(|f| f.into_iter().map(|(_, r)| archive[r].to_vec()).collect()).unwrap_or_default()
}

/// The file the game loads by `path` (no ".zs"): the loose file (a mod's over the game's), else the copy in the first
/// pack the catalog has it in. Host reads.
pub fn read_file(path: &str) -> Option<Vec<u8>> {
    let dictionaries = dictionaries();
    if let Some(d) = load(&format!("{path}.zs"), &dictionaries).or_else(|| load(path, &dictionaries)) {
        return Some(d);
    }
    let catalog = get()?;
    let pack = &catalog.packs[*catalog.files.get(path)?.first()? as usize];
    let archive = load(&format!("{pack}.zs"), &dictionaries).or_else(|| load(pack, &dictionaries))?;
    let files = crate::profile::libs::sarc::files(&archive).ok()?;
    let (_, range) = files.into_iter().find(|(name, _)| name == path)?;
    Some(archive[range].to_vec())
}
