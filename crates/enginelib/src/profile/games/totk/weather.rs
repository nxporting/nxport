// The Weather debug switch: fine weather while it is off, set as the game's scripts set it (wm::Module), and the weather
// left to the game again once it is on.

use std::sync::atomic::{AtomicBool, Ordering};

use super::wm::module::Module;

/// The first of the game's weathers: a blue sky.
const FINE: u64 = 0;

/// Whether the weather is the game's own (else fine), and whether fine weather is set now.
static OWN: AtomicBool = AtomicBool::new(true);
static SET: AtomicBool = AtomicBool::new(false);

pub fn install() {
    crate::profile::game_thread::each_frame(update);
}

pub fn own() -> bool {
    OWN.load(Ordering::Relaxed)
}

pub fn set_own(on: bool) {
    OWN.store(on, Ordering::Relaxed);
}

/// Between two frames.
fn update() {
    let fine = !own();
    if fine == SET.load(Ordering::Relaxed) {
        return;
    }
    let Some(world) = Module::instance() else { return };
    // SAFETY: on the thread that runs the game's scripts.
    unsafe {
        if fine {
            world.set_weather(FINE, true);
        } else {
            world.reset_weather(true);
        }
    }
    SET.store(fine, Ordering::Relaxed);
}
