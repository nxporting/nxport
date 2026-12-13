// engine::system::PauseMgr: what stands still under each type of pause. The types and what each stops come from a table
// of the game's (engine__system__PauseConfig in the Bootup pack); a type holds for as long as anyone asks for it.

use std::ffi::CStr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::guest::memory::{read_u32, read_u64, readable_exec};
use crate::profile::given::Given;

/// The game's PauseMgr.
#[derive(Clone, Copy)]
pub struct PauseMgr(u64);

/// One of its types (0x20 bytes): its name's hash, what it stops (a bit for each thing), and how many ask for it.
#[derive(Clone, Copy)]
#[repr(C)]
struct Type {
    name: u64,
    hash: u32,
    stops: [u32; 4],
    asked: u32,
}

impl PauseMgr {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        read_u64(base() + at.instance as u64).filter(|&m| m != 0).map(Self)
    }

    /// The hash the game names a type or a thing by.
    pub fn hash(name: &CStr) -> Option<u32> {
        let at = AT.get()?;
        // SAFETY: the game's hash function, of a C string.
        Some(unsafe { crate::guest::call(base() as usize + at.hash, &[name.as_ptr() as u64, 0]) } as u32)
    }

    // Its members.

    fn types(&self) -> Option<&[Type]> {
        let m = &AT.get()?.members;
        let (count, first) = (read_u32(self.0 + m.type_count)?.min(256) as usize, read_u64(self.0 + m.types)?);
        // SAFETY: the game's array of `count` types.
        Some(unsafe { std::slice::from_raw_parts(first as *const Type, count) })
    }

    /// The things there are to stop: the hashes of their names, and the bit of each in what a type stops.
    fn things(&self) -> Option<(u64, u64, u64)> {
        let m = &AT.get()?.members;
        let size = read_u32(self.0 + m.things_size)?.min(0x1000) as u64;
        Some((read_u64(self.0 + m.things)?, read_u64(self.0 + m.thing_bits)?, size))
    }

    /// What it tells when a type is asked for or released: (delegate, its function).
    fn told(&self) -> Option<(u64, usize)> {
        let at = self.0 + AT.get()?.members.told;
        let f = read_u64(read_u64(at)?).filter(|&f| readable_exec(f as usize))?;
        Some((at, f as usize))
    }

    // What the game does with it.

    /// Whether anyone asks for the type `hash` now.
    pub fn is_asked(&self, hash: u32) -> bool {
        self.types().is_some_and(|t| t.iter().any(|t| t.hash == hash && t.asked as i32 > 0))
    }

    /// Asks no more for the type `hash`.
    pub fn release(&self, hash: u32) {
        let Some(at) = AT.get() else { return };
        // SAFETY: the game's own release, on the thread that runs its scripts.
        unsafe { crate::guest::call(base() as usize + at.release, &[hash as u64]) };
    }

    // Added: what the development build had.

    /// Adds a type that stops these things (hashes of their names), if the game has none of that name. The game builds
    /// its types once at boot from PauseConfig, which has none for editing the map; the new one goes into the table
    /// built from it, kept sorted by hash as the game keeps it.
    pub fn add_type(&self, hash: u32, stops: &[u32]) -> Option<()> {
        let types = self.types()?;
        let Err(at) = types.binary_search_by_key(&hash, |t| t.hash) else { return Some(()) };
        let mut more = types.to_vec();
        more.insert(at, Type { name: 0, hash, stops: self.bits(stops)?, asked: 0 });
        // The game looks through them on other threads: never past the end of either.
        let more = more.leak();
        let m = &AT.get()?.members;
        // SAFETY: the game's own fields, written whole.
        unsafe {
            (*((self.0 + m.types) as *const AtomicU64)).store(more.as_ptr() as u64, Ordering::SeqCst);
            (*((self.0 + m.type_count) as *const AtomicU32)).store(more.len() as u32, Ordering::SeqCst);
        }
        Some(())
    }

    /// Asks for the type `hash`, as the game's script node does (retail has it only inlined there). On the thread that
    /// runs its scripts.
    pub fn request(&self, hash: u32) -> Option<()> {
        let found = self.types()?.iter().find(|t| t.hash == hash)?;
        let (delegate, told) = self.told()?;
        // SAFETY: the type's count of askers, and the game's delegate, as the script node uses them.
        unsafe {
            (*(&found.asked as *const u32 as *const AtomicU32)).fetch_add(1, Ordering::SeqCst);
            crate::guest::call(told, &[delegate, hash as u64, 1]);
        }
        Some(())
    }

    /// What a type that stops these things has in its bits.
    fn bits(&self, things: &[u32]) -> Option<[u32; 4]> {
        let (hashes, bits, size) = self.things()?;
        let mut out = [0u32; 4];
        for &thing in things {
            let at = (0..size).find(|i| read_u32(hashes + i * 4) == Some(thing))?;
            // SAFETY: the game's byte for that thing.
            let bit = unsafe { *((bits + at) as *const u8) };
            *out.get_mut(bit as usize / 32)? |= 1 << (bit % 32);
        }
        Some(out)
    }
}

// Modified: none.

fn base() -> u64 {
    crate::guest::exec::crash_handler::get_guest_base() as u64
}

/// Where a version of the game keeps it (main + offset), and its members.
pub struct At {
    pub instance: usize,
    pub hash: usize,
    pub release: usize,
    pub members: Members,
}

pub struct Members {
    pub type_count: u64,
    pub types: u64,
    pub things: u64,
    pub thing_bits: u64,
    pub things_size: u64,
    pub told: u64,
}

pub static AT: Given<At> = Given::new();
