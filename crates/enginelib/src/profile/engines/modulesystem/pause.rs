// ModuleSystem's pauses. What stands still under each type of pause is in a table of the game's
// (engine__system__PauseConfig); a type holds for as long as anyone asks for it.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::editor::{read_u32, read_u64, readable, readable_exec};

/// The type the editor asks for: the world stands still, while what is near goes on loading. The types development had for
/// this, DebugPause and ClickPause, stop the loading as well.
const TYPE: &std::ffi::CStr = c"SystemPauseWhileLoading";

/// Where the game's functions are (main + offset).
#[derive(Clone, Copy)]
pub struct Addrs {
    /// Static pointer to PauseMgr.
    pub mgr: usize,
    /// The hash of a type's name: (name, seed)
    pub hash: usize,
    /// PauseMgr's release of a type, by its hash.
    pub release: usize,
}

/// PauseMgr: its types (count, array), and what it tells of those asked for and released.
const TYPE_COUNT: u64 = 0x0;
const TYPES: u64 = 0x8;
const TOLD: u64 = 0x48;
/// A type: its name's hash, and how many ask for it.
const TYPE_STRIDE: u64 = 0x20;
const TYPE_HASH: u64 = 0x8;
const TYPE_ASKED: u64 = 0x1c;

/// Whether it is asked for, whether the editor wants it to be, and whether it is held off meanwhile.
static ASKED: AtomicBool = AtomicBool::new(false);
static WANTED: AtomicBool = AtomicBool::new(false);
static HELD_OFF: AtomicBool = AtomicBool::new(false);

pub fn asked() -> bool {
    ASKED.load(Ordering::Relaxed)
}

/// Wants the pause, or no more. Returns whether that is new: `apply` is then to be called on the game's main thread.
pub fn want(on: bool) -> bool {
    WANTED.swap(on, Ordering::Relaxed) != on
}

/// Holds the pause off while the world has something to finish, or no more. On the game's main thread.
pub fn hold_off(addrs: Addrs, on: bool) {
    if HELD_OFF.swap(on, Ordering::Relaxed) != on {
        apply(addrs);
    }
}

/// Asks for the pause, or asks no more. On the game's main thread.
pub fn apply(addrs: Addrs) {
    let on = WANTED.load(Ordering::Relaxed) && !HELD_OFF.load(Ordering::Relaxed);
    if asked() == on {
        return;
    }
    let base = crate::guest::exec::crash_handler::get_guest_base();
    // SAFETY: the game's functions and its live PauseMgr, on the thread that runs its scripts.
    unsafe {
        let hash = crate::guest::call(base + addrs.hash, &[TYPE.as_ptr() as u64, 0]) as u32;
        if !on {
            crate::guest::call(base + addrs.release, &[hash as u64]);
        } else if request((base + addrs.mgr) as u64, hash).is_none() {
            return;
        }
    }
    ASKED.store(on, Ordering::Relaxed);
}

/// Asks for a type as the game's script node does, where the code is inlined.
unsafe fn request(mgr: u64, hash: u32) -> Option<()> {
    let mgr = read_u64(mgr).filter(|&m| m != 0)?;
    let types = read_u64(mgr + TYPES)?;
    let found = (0..read_u32(mgr + TYPE_COUNT)?.min(256) as u64)
        .map(|i| types + i * TYPE_STRIDE)
        .find(|t| read_u32(t + TYPE_HASH) == Some(hash))?;
    let told = read_u64(read_u64(mgr + TOLD)?).filter(|&f| readable_exec(f as usize))?;
    if !readable(found + TYPE_ASKED, 4) {
        return None;
    }
    (*((found + TYPE_ASKED) as *const AtomicU32)).fetch_add(1, Ordering::SeqCst);
    crate::guest::call(told as usize, &[mgr + TOLD, hash as u64, 1]);
    Some(())
}
