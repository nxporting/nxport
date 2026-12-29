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
// - The race's frame counters (the race checker's frames in its state and in the race, and the stopwatches the race clock
//   and timed events count with) advance once per console frame: a count is added on the steps that complete one.
// - The goal line's crossing time inside the step (a count of milliseconds of a console frame) is scaled to the step's length.
// - The vehicle's and its body's frame counters (the state machine's timers and the move step's) count on those steps too, and a
//   model animation's frame advances by the step's share of a console frame.
// - An item object's whole per-step calc (movement, state, timers) runs on those steps only; its owner's input is another object's.
// The writers of the speed that run on events (collisions), and the frame counters of other systems, are not scaled.

use std::sync::atomic::{AtomicBool, Ordering};

use super::site::{FRAME, Q0, X0, X19, X20, X8, X9};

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
pub const CHECKER_FRAMES: u32 = 4;
pub const CHECKER_RACE_FRAMES: u32 = 5;
pub const STOPWATCH_UP: u32 = 6;
pub const STOPWATCH_DOWN: u32 = 7;
pub const LAP_INTERVAL: u32 = 8;
pub const VEHICLE_MOVE: u32 = 9;
pub const ANIMATION_RATE: u32 = 10;
pub const ITEM_CALC: u32 = 11;
/// Site ids from here are the entries of the profile's counter table.
pub const COUNTER: u32 = 0x1000;

/// Whether each vehicle and body counts on its current step.
static COUNTING: std::sync::Mutex<Vec<(u64, bool)>> = std::sync::Mutex::new(Vec::new());

fn set_counting(object: u64, counts: bool) {
    let mut all = COUNTING.lock().unwrap();
    match all.iter_mut().find(|e| e.0 == object) {
        Some(e) => e.1 = counts,
        None => all.push((object, counts)),
    }
}

fn counting(object: u64) -> bool {
    COUNTING.lock().unwrap().iter().find(|e| e.0 == object).map_or(true, |e| e.1)
}

/// The offset in the site frame of general register `r`.
fn reg_offset(r: u32) -> usize {
    if r < 18 {
        r as usize * 8
    } else {
        X19 + (r as usize - 19) * 8
    }
}

/// The frame counter's `add / sub / subs w, w, #1` (`word`) on the steps of `object` that do not complete a console frame leaves the
/// count as it was. A `subs` still takes the branches of a step: the flags are those of the step's decrement, and of a zero (or
/// below) counter they are the negative ones, so a counter that has run out does not signal again on the steps in between.
unsafe fn count(frame: usize, word: u32, object: u32) {
    let counts = counting(*((frame + reg_offset(object)) as *const u64));
    let rd = word & 31;
    let rn = (word >> 5) & 31;
    let old = *((frame + reg_offset(rn)) as *const u32) as i32;
    let result = match word >> 24 {
        0x11 => old.wrapping_add(counts as i32),
        _ => old.wrapping_sub(counts as i32),
    };
    if rd != 31 {
        *((frame + reg_offset(rd)) as *mut u64) = result as u32 as u64;
    }
    if word >> 24 == 0x71 {
        let by = if old <= 0 || counts { 1 } else { 0 };
        let (flag, overflow) = old.overflowing_sub(by);
        let nzcv = ((flag < 0) as u64) << 31 | ((flag == 0) as u64) << 30 | ((old as u32 >= by as u32) as u64) << 29 | (overflow as u64) << 28;
        *((frame + 0xc8) as *mut u64) = nzcv;
    }
}

/// Each counting object's progress through the console's frame: a step adds the step to it, and the count that completes a frame
/// is made.
static FRACTIONS: std::sync::Mutex<Vec<(u64, f64)>> = std::sync::Mutex::new(Vec::new());
/// What the checker's frame counter was given (its race counter follows it).
static CHECKER_COUNTED: AtomicBool = AtomicBool::new(true);

/// Whether this step of `object` completes a console frame.
fn completes_frame(object: u64) -> bool {
    let step = step() as f64;
    let mut all = FRACTIONS.lock().unwrap();
    let at = match all.iter().position(|e| e.0 == object) {
        Some(at) => at,
        None => {
            all.push((object, 0.0));
            all.len() - 1
        }
    };
    let mut done = all[at].1 + step;
    let completes = done >= 1.0 - 1e-6;
    if completes {
        done = (done - 1.0).max(0.0);
    }
    all[at].1 = done;
    completes
}

/// The speed each body had when its speed update began.
static BEFORE: std::sync::Mutex<Vec<(u64, f32)>> = std::sync::Mutex::new(Vec::new());

/// The hook of every site: `id` says which.
pub unsafe extern "C" fn site(frame: usize, id: u32) -> u64 {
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
        // The frame counters' `add 1` is replaced: the register it adds to (x8, or x9 for the race counter) gets the 1 on the
        // steps that complete a console frame. The stopwatches count in x0's object, the checker in x19's.
        CHECKER_FRAMES => {
            let counted = completes_frame(body);
            CHECKER_COUNTED.store(counted, Ordering::Relaxed);
            *((frame + X8) as *mut u64) += counted as u64;
        }
        CHECKER_RACE_FRAMES => {
            *((frame + X9) as *mut u64) += CHECKER_COUNTED.load(Ordering::Relaxed) as u64;
        }
        // The milliseconds from the step's start to the goal line (the game takes the line's crossing within one console frame's
        // extrapolation, 1..17 ms): it is a fraction of the step, so it is that many milliseconds of the step's own length.
        LAP_INTERVAL => {
            let ms = *((frame + X20) as *const u32);
            *((frame + X0) as *mut u64) = (ms as f64 * step as f64).round() as u64;
        }
        STOPWATCH_UP | STOPWATCH_DOWN => {
            let object = *((frame + X0) as *const u64);
            if completes_frame(object) {
                let count = (frame + X8) as *mut u64;
                *count = if id == STOPWATCH_UP { *count + 1 } else { *count - 1 };
            }
        }
        VEHICLE_MOVE => {
            let vehicle = *((frame + X0) as *const u64);
            let counts = completes_frame(vehicle);
            set_counting(vehicle, counts);
            set_counting(*((vehicle as usize + 0x28) as *const u64), counts);
        }
        // The animation's rate, just loaded into s1.
        ANIMATION_RATE => {
            *((frame + Q0 + 0x10) as *mut f32) *= step;
        }
        // An item's calc is made on the steps that complete a console frame only.
        ITEM_CALC => {
            let skip = !completes_frame(*((frame + X0) as *const u64));
            return skip as u64;
        }
        id if id >= COUNTER => {
            let c = &super::v3_0_4::COUNTERS[(id - COUNTER) as usize];
            count(frame, c.word, c.object);
        }
        _ => {}
    }
    0
}

/// The kart body's speed along its axis.
const SPEED: usize = 0x37c;
