// ModuleSystem's pauses. What stands still under each type of pause is in a table of the game's
// (engine__system__PauseConfig); a type holds for as long as anyone asks for it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;

use crate::guest::memory::{read_u32, read_u64, readable_exec};

/// Where a version of the game keeps what this reads (offsets), given by the game's profile.
pub struct Layout {
    /// PauseMgr: its types (count, array), the things there are to stop (a hash table of their names' hashes, the bit of each in
    /// what a type stops, the size of both), and what it tells of those asked for and released.
    pub type_count: u64,
    pub types: u64,
    pub things: u64,
    pub thing_bits: u64,
    pub things_size: u64,
    pub told: u64,
    pub type_stride: u64,
    pub type_hash: u64,
    pub type_asked: u64,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The layout given; asked for only by what the profile set up after giving it.
fn l() -> &'static Layout {
    LAYOUT.get().expect("pause_mgr: no layout given")
}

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

/// A type: its name's hash, what it stops (a bit for each thing), and how many ask for it.
#[derive(Clone, Copy)]
#[repr(C)]
struct Type {
    name: u64,
    hash: u32,
    stops: [u32; 4],
    asked: u32,
}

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
    crate::profile::engines::modulesystem::engine::framework::sp_step_rate::slow((base + addrs.time_rates) as u64, on);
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
    let (Some(count), Some(first)) = (read_u32(mgr + l().type_count), read_u64(mgr + l().types)) else { return false };
    (0..count.min(256) as u64).map(|i| first + i * l().type_stride).any(|t| {
        read_u32(t + l().type_hash).is_some_and(|h| hashes.contains(&h)) && read_u32(t + l().type_asked).is_some_and(|n| n as i32 > 0)
    })
}

/// Adds a type that stops these things, if the game has none of that name. The game builds its types once at boot from
/// PauseConfig in the Bootup pack, which has none for editing the map; the editor's goes into the table built from it,
/// kept sorted by hash as the game keeps it.
unsafe fn add_type(mgr: u64, hash: u32, stops: &[u32]) -> Option<()> {
    let mgr = read_u64(mgr).filter(|&m| m != 0)?;
    let (count, first) = (read_u32(mgr + l().type_count)?.min(256) as usize, read_u64(mgr + l().types)?);
    let types = std::slice::from_raw_parts(first as *const Type, count);
    let Err(at) = types.binary_search_by_key(&hash, |t| t.hash) else { return Some(()) };
    let mut more = types.to_vec();
    more.insert(at, Type { name: 0, hash, stops: bits(mgr, stops)?, asked: 0 });
    // The game looks through them on other threads: never past the end of either.
    let more = more.leak();
    (*((mgr + l().types) as *const AtomicU64)).store(more.as_ptr() as u64, Ordering::SeqCst);
    (*((mgr + l().type_count) as *const AtomicU32)).store(more.len() as u32, Ordering::SeqCst);
    Some(())
}

/// What a type that stops these things (hashes of their names) has in `stops`.
unsafe fn bits(mgr: u64, things: &[u32]) -> Option<[u32; 4]> {
    let size = read_u32(mgr + l().things_size)?.min(0x1000) as u64;
    let (hashes, bits) = (read_u64(mgr + l().things)?, read_u64(mgr + l().thing_bits)?);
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
    let types = read_u64(mgr + l().types)?;
    let found = (0..read_u32(mgr + l().type_count)?.min(256) as u64)
        .map(|i| types + i * l().type_stride)
        .find(|t| read_u32(t + l().type_hash) == Some(hash))?;
    let told = read_u64(read_u64(mgr + l().told)?).filter(|&f| readable_exec(f as usize))?;
    (*((found + l().type_asked) as *const AtomicU32)).fetch_add(1, Ordering::SeqCst);
    crate::guest::call(told as usize, &[mgr + l().told, hash as u64, 1]);
    Some(())
}
