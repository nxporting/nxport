// No blood moons while the editor is used, for which the game would leave the editor's view and make the world anew: neither
// those of midnight nor those it calls when it runs short of room for objects, memory and the like (the editor loads more
// than the game would). All start once the world says it is the night of one.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static ALLOWED: AtomicBool = AtomicBool::new(true);

pub fn allowed() -> bool {
    ALLOWED.load(Ordering::Relaxed)
}

pub fn allow(on: bool) {
    ALLOWED.store(on, Ordering::Relaxed);
}

/// The game's own method.
static IS_NIGHT: AtomicUsize = AtomicUsize::new(0);

/// `method`: where the world's vtable has IsBloodyMoonNight, which is main+`is_night`.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, method: usize, is_night: usize) {
    match crate::guest::hook::Override::new(base, mem_space, method, is_night, crate::hle!(is_blood_moon_night(_, _, _))) {
        Ok(o) => {
            IS_NIGHT.store(o.own, Ordering::Relaxed);
            o.set(true);
        }
        Err(e) => println!("[!] Blood moons: main+{method:#x}: {e} (not IsBloodyMoonNight)"),
    }
}

#[cfg(nx_runtime)]
unsafe extern "C" fn is_blood_moon_night(world: u64, or_day: u64, or_ending: u64) -> u32 {
    if allowed() {
        crate::guest::call(IS_NIGHT.load(Ordering::Relaxed), &[world, or_day, or_ending]) as u32
    } else {
        0
    }
}
