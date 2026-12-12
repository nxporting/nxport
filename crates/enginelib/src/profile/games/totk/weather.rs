// Fine weather while the editor is used: the weather is set as the game's scripts set it, and left to itself again after.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use crate::editor::read_u64;

/// Where the game's functions are (main + offset).
pub struct Addrs {
    /// Points at the static pointer to the world manager.
    pub world: usize,
    /// (world manager, weather, at once), and (world manager, at once).
    pub set: usize,
    pub reset: usize,
}

/// The first of the game's weathers: a blue sky.
const FINE: u64 = 0;

static ADDRS: OnceLock<Addrs> = OnceLock::new();
/// Whether the weather is the game's while the editor is used, and whether it is set now.
static OWN: AtomicBool = AtomicBool::new(false);
static SET: AtomicBool = AtomicBool::new(false);

pub fn install(addrs: Addrs) {
    if ADDRS.set(addrs).is_ok() {
        crate::editor::game_thread::each_frame(update);
    }
}

pub fn own() -> bool {
    OWN.load(Ordering::Relaxed)
}

pub fn set_own(on: bool) {
    OWN.store(on, Ordering::Relaxed);
}

/// Between two frames.
fn update() {
    let fine = crate::editor::is_active() && !own();
    if fine == SET.load(Ordering::Relaxed) {
        return;
    }
    let Some(a) = ADDRS.get() else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let Some(world) = read_u64((base + a.world) as u64).and_then(read_u64).filter(|&w| w != 0) else { return };
    // SAFETY: the game's functions and its live world manager, on the thread that runs its scripts.
    unsafe {
        if fine {
            crate::guest::call(base + a.set, &[world, FINE, 1]);
        } else {
            crate::guest::call(base + a.reset, &[world, 1]);
        }
    }
    SET.store(fine, Ordering::Relaxed);
}
