// ModuleSystem's pauses. What stands still under each type of pause is in a table of the game's
// (engine__system__PauseConfig); a type holds for as long as anyone asks for it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;

use crate::editor::{read_u32, read_u64, readable, readable_exec};

/// The type the editor asks for, which is added to the game's, and the things it stops: the world stands still, while what is
/// near goes on loading.
const TYPE: &std::ffi::CStr = c"MapEditPause";
const STOPS: [&std::ffi::CStr; 18] = [
    c"Custom_ASGlobalFrame",
    c"Custom_ActorCalcExceptFarDelete",
    c"Custom_AllowStartScript",
    c"Custom_AmiiboMgr",
    c"Custom_AutoPlacementMgr",
    c"Custom_AutoSaveCount",
    c"Custom_ChallengeFollowerMgr",
    c"Custom_Chemical",
    c"Custom_CompanionMgrSummon",
    c"Custom_CraftSignboardMgr",
    c"Custom_DragonMgr",
    c"Custom_EnergyGaugeMgr",
    c"Custom_Footprint",
    c"Custom_GameBalance",
    c"Custom_PhysicsUpdateWorld",
    c"Custom_PlayReportCount",
    c"Custom_TimerMgr",
    c"Custom_WorldMgr",
];

/// The types the game asks for while it goes to another place. (LoadingPause is also asked for where it only waits for what
/// is around.)
const LOADING: [&std::ffi::CStr; 2] = [c"SceneTransition", c"SceneBeginning"];

/// Where the game's functions are (main + offset).
#[derive(Clone, Copy)]
pub struct Addrs {
    /// Static pointer to PauseMgr.
    pub mgr: usize,
    /// The hash of a type's name: (name, seed)
    pub hash: usize,
    /// PauseMgr's release of a type, by its hash.
    pub release: usize,
    /// Points at the static pointer to the slow motion's manager.
    pub time_rates: usize,
}

/// PauseMgr: its types (count, array), the things there are to stop (a hash table of their names' hashes, the bit of each in
/// what a type stops, the size of both), and what it tells of those asked for and released.
const TYPE_COUNT: u64 = 0x0;
const TYPES: u64 = 0x8;
const THINGS: u64 = 0x10;
const THING_BITS: u64 = 0x18;
const THINGS_SIZE: u64 = 0x24;
const TOLD: u64 = 0x48;
/// A type: its name's hash, what it stops (a bit for each thing), and how many ask for it.
#[derive(Clone, Copy)]
#[repr(C)]
struct Type {
    name: u64,
    hash: u32,
    stops: [u32; 4],
    asked: u32,
}

const TYPE_STRIDE: u64 = 0x20;
const TYPE_HASH: u64 = 0x8;
const TYPE_ASKED: u64 = 0x1c;

/// Whether it is asked for, and whether the editor wants it to be.
static ASKED: AtomicBool = AtomicBool::new(false);
static WANTED: AtomicBool = AtomicBool::new(false);

pub fn asked() -> bool {
    ASKED.load(Ordering::Relaxed)
}

/// Wants the pause, or no more. Returns whether that is new: `apply` is then to be called on the game's main thread.
pub fn want(on: bool) -> bool {
    WANTED.swap(on, Ordering::Relaxed) != on
}

/// Asks for the pause, or asks no more; and for time to all but stand still, for the actors that go on (starting.rs). On the
/// game's main thread.
pub fn apply(addrs: Addrs) {
    let on = WANTED.load(Ordering::Relaxed);
    if asked() == on {
        return;
    }
    let base = crate::guest::exec::crash_handler::get_guest_base();
    super::time_rate::slow((base + addrs.time_rates) as u64, on);
    // SAFETY: the game's functions and its live PauseMgr, on the thread that runs its scripts.
    unsafe {
        let hash_of = |name: &std::ffi::CStr| crate::guest::call(base + addrs.hash, &[name.as_ptr() as u64, 0]) as u32;
        let hash = hash_of(TYPE);
        if on && add_type((base + addrs.mgr) as u64, hash, &STOPS.map(hash_of)).is_none() {
            return;
        }
        if !on {
            crate::guest::call(base + addrs.release, &[hash as u64]);
        } else if request((base + addrs.mgr) as u64, hash).is_none() {
            return;
        }
    }
    ASKED.store(on, Ordering::Relaxed);
}

/// Whether the game is going to another place. On the game's main thread.
pub fn loading(addrs: Addrs) -> bool {
    static HASHES: OnceLock<[u32; 2]> = OnceLock::new();
    let base = crate::guest::exec::crash_handler::get_guest_base();
    // SAFETY: the game's function, of its own kind of string.
    let hash = |name: &std::ffi::CStr| unsafe { crate::guest::call(base + addrs.hash, &[name.as_ptr() as u64, 0]) as u32 };
    let hashes = HASHES.get_or_init(|| LOADING.map(hash));
    let Some(mgr) = read_u64((base + addrs.mgr) as u64).filter(|&m| m != 0) else { return false };
    let (Some(count), Some(first)) = (read_u32(mgr + TYPE_COUNT), read_u64(mgr + TYPES)) else { return false };
    (0..count.min(256) as u64).map(|i| first + i * TYPE_STRIDE).any(|t| {
        read_u32(t + TYPE_HASH).is_some_and(|h| hashes.contains(&h)) && read_u32(t + TYPE_ASKED).is_some_and(|n| n as i32 > 0)
    })
}

/// Adds a type that stops these things, if the game has none of that name.
unsafe fn add_type(mgr: u64, hash: u32, stops: &[u32]) -> Option<()> {
    let mgr = read_u64(mgr).filter(|&m| m != 0)?;
    let (count, first) = (read_u32(mgr + TYPE_COUNT)?.min(256) as usize, read_u64(mgr + TYPES)?);
    if !readable(first, count as u64 * TYPE_STRIDE) {
        return None;
    }
    let types = std::slice::from_raw_parts(first as *const Type, count);
    let Err(at) = types.binary_search_by_key(&hash, |t| t.hash) else { return Some(()) };
    let mut more = types.to_vec();
    more.insert(at, Type { name: 0, hash, stops: bits(mgr, stops)?, asked: 0 });
    // The game looks through them on other threads: never past the end of either.
    let more = more.leak();
    (*((mgr + TYPES) as *const AtomicU64)).store(more.as_ptr() as u64, Ordering::SeqCst);
    (*((mgr + TYPE_COUNT) as *const AtomicU32)).store(more.len() as u32, Ordering::SeqCst);
    Some(())
}

/// What a type that stops these things (hashes of their names) has in `stops`.
unsafe fn bits(mgr: u64, things: &[u32]) -> Option<[u32; 4]> {
    let size = read_u32(mgr + THINGS_SIZE)?.min(0x1000) as u64;
    let (hashes, bits) = (read_u64(mgr + THINGS)?, read_u64(mgr + THING_BITS)?);
    if !readable(hashes, size * 4) || !readable(bits, size) {
        return None;
    }
    let mut out = [0u32; 4];
    for &thing in things {
        let at = (0..size).find(|i| read_u32(hashes + i * 4) == Some(thing))?;
        let bit = *((bits + at) as *const u8);
        *out.get_mut(bit as usize / 32)? |= 1 << (bit % 32);
    }
    Some(out)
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
