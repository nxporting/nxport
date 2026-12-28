// Mario Kart 8 Deluxe above 60 fps. The game steps by whole frames at the console's 60 per second: the vsync event is
// the clock, and each kart's position moves by a distance per frame (KartVehicleBody: the displacement, and the speed
// along the kart's axis, which the speed update changes by terms added and factors multiplied every frame). With the vsync
// event at a higher rate, those quantities are scaled by the step, the console's frame time over the frame time now
// (60 / rate), so a kart covers the same distance, speeds up and slows down at the same rate in real time.
//
// - The displacement added to the position is scaled after the game's clamp against the body's speed limit, which is a
//   per-frame distance too.
// - The speed update (one function, every term in it is per frame) is scaled as a whole: the change it made to the speed
//   times the step. Exact for terms that are added; for a factor applied after an added term it is the first order of
//   the per-frame map (the error is second order in the factor's distance from 1).
// - The speed's per-frame smoothing in the kart's move step (the store at main+0x182284) is scaled the same way.
// Counters of frames, and the writers of the speed that run on events (collisions), are not scaled.

use std::sync::atomic::{AtomicBool, Ordering};

use super::site::{FRAME, X19, X8};

/// Hooks are in the game's code and the setting is on.
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn set_active(on: bool) {
    ACTIVE.store(on, Ordering::Relaxed);
}

/// Whether the game's time follows the vsync event's rate (it does not run fast above 60 fps).
pub fn real_time() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// The console's frame time over the frame time now.
pub fn step() -> f32 {
    60.0 / crate::horizon::vi::vsync_rate().max(1) as f32
}

/// The vsync event follows the frame-rate limit (not below the console's 60).
pub fn tick() {
    if ACTIVE.load(Ordering::Relaxed) {
        crate::horizon::vi::set_vsync_rate(crate::host::live::frame_limit().max(60));
    }
}

pub const DISPLACEMENT: u32 = 0;
pub const SPEED_ENTER: u32 = 1;
pub const SPEED_LEAVE: u32 = 2;
pub const SPEED_SET: u32 = 3;

/// The speed each body had when its speed update began.
static BEFORE: std::sync::Mutex<Vec<(u64, f32)>> = std::sync::Mutex::new(Vec::new());

/// The hook of every site: `id` says which.
pub unsafe extern "C" fn site(frame: usize, id: u32) {
    let step = step();
    let body = *((frame + X19) as *const u64);
    let speed = (body as usize + SPEED) as *mut f32;
    match id {
        // The displacement vector at sp+8, before the game adds it to the position.
        DISPLACEMENT => {
            let v = (frame + FRAME + 8) as *mut f32;
            for k in 0..3 {
                *v.add(k) *= step;
            }
        }
        SPEED_ENTER => {
            let mut b = BEFORE.lock().unwrap();
            match b.iter_mut().find(|e| e.0 == body) {
                Some(e) => e.1 = *speed,
                None => b.push((body, *speed)),
            }
        }
        SPEED_LEAVE => {
            let before = BEFORE.lock().unwrap().iter().find(|e| e.0 == body).map(|e| e.1);
            if let Some(before) = before {
                *speed = before + (*speed - before) * step;
            }
        }
        // The speed the per-frame smoothing (main+0x181f9c) is about to store, in the frame's x8.
        SPEED_SET => {
            let new = (frame + X8) as *mut f32;
            *new = *speed + (*new - *speed) * step;
        }
        _ => {}
    }
}

/// The kart body's speed along its axis.
const SPEED: usize = 0x37c;
