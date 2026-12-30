// Blood moon switch: no blood moons while the editor is used (the game would leave the editor's view and rebuild the
// world): neither the midnight ones nor those it starts when it runs short of room. Every one starts once
// IsBloodyMoonNight says so, which this answers. A moon left due would still colour the sky, so the game's own end of a
// due moon runs on its time object.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static ALLOWED: AtomicBool = AtomicBool::new(true);

#[cfg(nx_runtime)]
/// Keeps the menu's choice for the next start (totk.enhancements.blood_moons).
pub fn remember(on: bool) {
    crate::config::remember(|p| p.totk.enhancements.blood_moons = Some(on));
}

pub fn allowed() -> bool {
    ALLOWED.load(Ordering::Relaxed)
}

pub fn allow(on: bool) {
    ALLOWED.store(on, Ordering::Relaxed);
}

/// The game's own method.
static IS_NIGHT: AtomicUsize = AtomicUsize::new(0);

/// The game's own end of a due moon, run on the world's time object.
static END_DUE: AtomicUsize = AtomicUsize::new(0);

/// `method`: where the world's vtable has IsBloodyMoonNight, which is main+`is_night`; `end_due`: the method that ends a due moon
/// on the time object, main+`end_due`.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, method: usize, is_night: usize, end_due: usize) {
    allow(crate::settings::get().totk.enhancements.blood_moons);
    match crate::guest::hook::Override::new(base, mem_space, method, is_night, crate::hle!(is_blood_moon_night(_, _, _))) {
        Ok(o) => {
            IS_NIGHT.store(o.own, Ordering::Relaxed);
            END_DUE.store(base + end_due, Ordering::Relaxed);
            o.set(true);
        }
        Err(e) => println!("[!] Blood moons: main+{method:#x}: {e} (not IsBloodyMoonNight)"),
    }
}

#[cfg(nx_runtime)]
unsafe extern "C" fn is_blood_moon_night(world: u64, or_day: u64, or_ending: u64) -> u32 {
    let due = crate::guest::call(IS_NIGHT.load(Ordering::Relaxed), &[world, or_day, or_ending]) as u32 & 1;
    if allowed() || due == 0 {
        return due;
    }
    let time = std::ptr::read((world + 0x10) as *const u64);
    crate::guest::call(END_DUE.load(Ordering::Relaxed), &[time]);
    0
}
