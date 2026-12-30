// engine::system::PauseMgr: what stands still under each type of pause. The types and what each stops come from a table
// of the game's (engine__system__PauseConfig in the Bootup pack); a type holds for as long as anyone asks for it.

use std::ffi::CStr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::guest::memory::{read_u32, read_u64, readable_exec};
use crate::profile::given::{in_main, Given};

/// The game's PauseMgr.
#[derive(Clone, Copy)]
pub struct PauseMgr(u64);

/// One of its types (TYPE_SIZE bytes, kept sorted by hash): its name's hash, what it stops (a bit for each thing), and how
/// many ask for it, where the version keeps them (At).
const TYPE_SIZE: usize = 0x20;
type Type = [u8; TYPE_SIZE];

fn type_hash(t: &Type) -> u32 {
    u32::from_le_bytes(t[8..12].try_into().unwrap())
}

impl PauseMgr {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        read_u64(in_main(AT.get()?.instance)).filter(|&m| m != 0).map(Self)
    }

    // Members.

    fn types(&self) -> Option<&[Type]> {
        let m = AT.get()?;
        let (count, first) = (read_u32(self.0 + m.type_count)?.min(256) as usize, read_u64(self.0 + m.types)?);
        // SAFETY: the game's array of `count` types.
        Some(unsafe { std::slice::from_raw_parts(first as *const Type, count) })
    }

    /// What it tells when a type is asked for or released: (delegate, its function).
    fn told(&self) -> Option<(u64, usize)> {
        let at = self.0 + AT.get()?.told;
        let f = read_u64(read_u64(at)?).filter(|&f| readable_exec(f as usize))?;
        Some((at, f as usize))
    }

    // Methods.

    /// The hash the game names a type or a thing by.
    pub fn hash(name: &CStr) -> Option<u32> {
        // SAFETY: the game's hash function, of a C string.
        Some(unsafe { crate::guest::call(in_main(AT.get()?.hash) as usize, &[name.as_ptr() as u64, 0]) } as u32)
    }

    /// Whether anyone asks for the type `hash` now.
    pub fn is_asked(&self, hash: u32) -> bool {
        let Some(m) = AT.get() else { return false };
        let asked = |t: &Type| i32::from_le_bytes(t[m.type_asked..m.type_asked + 4].try_into().unwrap());
        self.types().is_some_and(|t| t.iter().any(|t| type_hash(t) == hash && asked(t) > 0))
    }

    /// Asks no more for the type `hash`.
    pub fn release(&self, hash: u32) {
        let Some(at) = AT.get() else { return };
        // SAFETY: the game's own release, on the thread that runs its scripts.
        unsafe { crate::guest::call(in_main(at.release) as usize, &[hash as u64]) };
    }

    // Added methods.

    /// Adds a type that stops these things (hashes of their names), if the game has none of that name. The game builds
    /// its types once at boot from PauseConfig, which has none for editing the map; the new one goes into the table
    /// built from it, kept sorted by hash as the game keeps it. Between two frames: during one, the game looks through
    /// its types on several threads.
    pub fn add_type(&self, hash: u32, stops: &[u32]) -> Option<()> {
        let m = AT.get()?;
        let types = self.types()?;
        let Err(at) = types.binary_search_by_key(&hash, type_hash) else { return Some(()) };
        let mut t: Type = [0; TYPE_SIZE];
        t[8..12].copy_from_slice(&hash.to_le_bytes());
        let bits = self.bits(stops)?;
        t[m.type_stops..m.type_stops + 8 * m.stop_words].copy_from_slice(&bits[..8 * m.stop_words]);
        let mut more = types.to_vec();
        more.insert(at, t);
        let more = more.leak();
        // SAFETY: the game's own fields, written whole.
        unsafe {
            (*((self.0 + m.types) as *const AtomicU64)).store(more.as_ptr() as u64, Ordering::SeqCst);
            (*((self.0 + m.type_count) as *const AtomicU32)).store(more.len() as u32, Ordering::SeqCst);
        }
        Some(())
    }

    /// Asks for the type `hash`, as the game's script node does. On the thread that runs its scripts.
    pub fn request(&self, hash: u32) -> Option<()> {
        let m = AT.get()?;
        let found = self.types()?.iter().find(|t| type_hash(t) == hash)?;
        let (delegate, told) = self.told()?;
        // SAFETY: the type's count of askers, and the game's delegate, as the script node uses them.
        unsafe {
            (*(found.as_ptr().add(m.type_asked) as *const AtomicU32)).fetch_add(1, Ordering::SeqCst);
            crate::guest::call(told, &[delegate, hash as u64, 1]);
        }
        Some(())
    }

    /// What a type that stops these things has in its bits (little-endian, up to 16 bytes).
    fn bits(&self, things: &[u32]) -> Option<[u8; 16]> {
        let m = AT.get()?;
        let size = read_u32(self.0 + m.things_size)?.min(0x1000) as u64;
        let first = read_u64(self.0 + m.things)?;
        let mut out = [0u8; 16];
        for &thing in things {
            let bit = match m.things_kind {
                // A table of name hashes and, beside it, a byte per entry: the thing's bit.
                Things::Table { bits } => {
                    let at = (0..size).find(|i| read_u32(first + i * 4) == Some(thing))?;
                    let table = read_u64(self.0 + bits)?;
                    // SAFETY: the game's byte for that thing.
                    unsafe { *((table + at) as *const u8) as usize }
                }
                // Records (name, hash at +8) sorted by hash: the thing's bit is its place.
                Things::Records { stride } => (0..size).position(|i| read_u32(first + i * stride + 8) == Some(thing))?,
            };
            *out.get_mut(bit / 8)? |= 1 << (bit % 8);
        }
        Some(out)
    }
}

/// How a version lists the things a pause can stop.
pub enum Things {
    /// An open table of name hashes (things_size entries) and a table of each one's bit (the pointer at mgr + bits).
    Table { bits: u64 },
    /// Records of `stride` bytes (a name, its hash at +8), sorted by hash; a thing's bit is its index.
    Records { stride: u64 },
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    pub instance: usize,
    pub hash: usize,
    pub release: usize,
    pub type_count: u64,
    pub types: u64,
    pub things: u64,
    pub things_kind: Things,
    pub things_size: u64,
    pub told: u64,
    /// In a type: what it stops (stop_words 64-bit words) and its count of askers (u32).
    pub type_stops: usize,
    pub stop_words: usize,
    pub type_asked: usize,
}

pub static AT: Given<At> = Given::new();
