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
    let slot = (base + method) as *mut usize;
    if std::ptr::read(slot) != base + is_night {
        println!("[!] Blood moons: main+{method:#x} is not IsBloodyMoonNight");
        return;
    }
    IS_NIGHT.store(base + is_night, Ordering::Relaxed);
    std::ptr::write(slot, mem_space.make_hle_trampoline(crate::hle!(is_blood_moon_night(_, _, _))) as usize);
}

#[cfg(nx_runtime)]
unsafe extern "C" fn is_blood_moon_night(world: u64, or_day: u64, or_ending: u64) -> u32 {
    if allowed() {
        crate::guest::call(IS_NIGHT.load(Ordering::Relaxed), &[world, or_day, or_ending]) as u32
    } else {
        0
    }
}
