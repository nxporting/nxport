// Load around camera: the game's first reference position (the player's) is set to where the camera is, and the player's
// place is kept as the last extra one, so both are loaded. The player's update would set the first one back every frame;
// it does not while a cutscene keeps it, and now while the editor has it either.
// The static collision sections and the nav mesh tiles are not loaded from reference positions: the game's per-frame
// distribution of the focus actor's place hands it to each system (the section loader's centre, the nav mesh manager's
// centre, ...). Each of those has one centre, so while the camera has it, the player's sections and tiles are let go;
// the editor keeps the world standing still until the sections are back.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::profile::engines::modulesystem::engine::actor::reference_position::ReferencePositions;

/// The player's position (the first), and the extra one the player's place is kept as (the last: the game fills them
/// from the first).
const PLAYER: u64 = 0;
const KEPT: u64 = 3;

/// Whether the editor has the first one, and the player's place before it did.
static TAKEN: AtomicBool = AtomicBool::new(false);
static PLAYERS: Mutex<[f32; 3]> = Mutex::new([0.0; 3]);

/// Set when the player's place is given back, until the ground around him is loaded; and how often the focus place was
/// handed out since. At the second time, each system has had the first one's and updated from it.
static RETURNING: AtomicBool = AtomicBool::new(false);
static HANDED_OUT: AtomicU32 = AtomicU32::new(0);

/// Whether the ground around the player is still to come back after the camera had the place, as its loader says. (Not the
/// nav mesh: nothing stands on it, and its loader may settle on another tile block than before.) On the game's main thread.
pub fn player_area_pending() -> bool {
    if !RETURNING.load(Ordering::Relaxed) {
        return false;
    }
    let here = HANDED_OUT.load(Ordering::Relaxed) >= 2 && crate::profile::engines::modulesystem::scene::static_compound_body_mgr::StaticCompoundBodyMgr::instance().is_none_or(|m| m.around_loaded());
    if here || crate::profile::engines::modulesystem::engine::system::map_edit_pause::game_goes_elsewhere() {
        RETURNING.store(false, Ordering::Relaxed);
        return false;
    }
    true
}

/// Where the player is, also while the editor has his place. On the game's main thread.
pub fn player_place() -> Option<[f32; 3]> {
    if TAKEN.load(Ordering::Relaxed) {
        return Some(*PLAYERS.lock().unwrap());
    }
    ReferencePositions::instance()?.try_get(PLAYER)
}

/// Where the camera is, as the systems with one centre are given it.
#[repr(align(16))]
struct Place([AtomicU32; 3]);

static PLACE: Place = Place([const { AtomicU32::new(0) }; 3]);

/// Has the game load the world around `place` instead of the player, and around where the player was too; or around the
/// player again. On the game's main thread.
pub fn set(place: Option<[f32; 3]>) {
    if place.is_some() && crate::profile::engines::modulesystem::engine::system::map_edit_pause::game_goes_elsewhere() {
        return;
    }
    let Some(positions) = ReferencePositions::instance() else { return };
    let mut players = PLAYERS.lock().unwrap();
    match place {
        Some(place) => {
            if !TAKEN.load(Ordering::Relaxed) {
                let Some(player) = positions.try_get(PLAYER) else { return };
                *players = player;
                RETURNING.store(false, Ordering::Relaxed);
                TAKEN.store(true, Ordering::Relaxed);
            }
            for (to, v) in PLACE.0.iter().zip(place) {
                to.store(v.to_bits(), Ordering::Relaxed);
            }
            positions.set(place, PLAYER);
            positions.set_extra(*players, KEPT);
        }
        None if TAKEN.swap(false, Ordering::Relaxed) => {
            positions.set(*players, PLAYER);
            positions.clear_extra(KEPT);
            HANDED_OUT.store(0, Ordering::Relaxed);
            RETURNING.store(true, Ordering::Relaxed);
        }
        None => {}
    }
}

/// Has the game load the world around the free camera, or around the player again.
pub fn around_camera(on: bool) {
    crate::profile::game_thread::post(move || set(on.then(|| (crate::profile::engines::modulesystem::engine::debug::debug_camera::CAMERA.get()?.eye)()).flatten()));
}

/// Between two frames: another place is loaded around the player.
fn update() {
    if TAKEN.load(Ordering::Relaxed) && crate::profile::engines::modulesystem::engine::system::map_edit_pause::game_goes_elsewhere() {
        set(None);
    }
}

// Hooks: the player's update, where it looks at how many cutscenes keep the first position and skips setting it
// (a count in the reference position manager), now also skips it while the editor has it.

/// Where the manager keeps that count (from the version's own load of it).
static COUNT_AT: AtomicUsize = AtomicUsize::new(0);

/// Sets this up for the game, before its code runs.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, at: At) {
    let (site, was) = (at.kept, at.kept_code);
    let Some((code, count_at)) = replacement(was) else {
        println!("[!] Reference position: main+{site:#x}: not the expected count check");
        return;
    };
    COUNT_AT.store(count_at, Ordering::Relaxed);
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, site, &was, code, 1, crate::hle!(kept(_))) {
        println!("[!] Reference position: main+{site:#x}: {e}");
        return;
    }
    install_focus(base, mem_space, at.focus, at.focus_code);
    crate::profile::game_thread::each_frame(update);
}

/// The focus actor's place as the distribution of it takes it: the instruction that makes the pointer to it (`add xD, xN,
/// #offset`, the actor's place member) is replaced by a call that gives it, or where the camera is. The registers a call
/// may change are dead there (a call came just before).
#[cfg(nx_runtime)]
unsafe fn install_focus(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, site: usize, was: u32) {
    const ADD_X: u32 = 0x9100_0000;
    if was & 0xffc0_0000 != ADD_X {
        println!("[!] Focus place: main+{site:#x}: not the expected pointer to the place");
        return;
    }
    let (rd, rn) = (was & 31, (was >> 5) & 31);
    PLACE_OFFSET.store(((was >> 10) & 0xfff) as usize, Ordering::Relaxed);
    let at = (base + site) as *mut u32;
    if std::ptr::read(at) != was {
        println!("[!] Focus place: main+{site:#x}: unexpected code");
        return;
    }
    let cave = mem_space.make_code_block(6) as usize;
    let tramp = mem_space.make_hle_trampoline(crate::hle!(focus(_))) as usize;
    let b = |from: usize, to: usize, link: bool| -> Option<u32> {
        let d = to as i64 - from as i64;
        (d.abs() < 1 << 27).then(|| (if link { 0x9400_0000 } else { 0x1400_0000 }) | ((d >> 2) as u32 & 0x03ff_ffff))
    };
    let (Some(to_cave), Some(call), Some(back)) = (b(at as usize, cave, false), b(cave + 8, tramp, true), b(cave + 20, at as usize + 4, false)) else {
        println!("[!] Focus place: main+{site:#x}: out of branch range");
        return;
    };
    let code: [u32; 6] = [
        0xa9bf_7bfd,           // stp x29, x30, [sp, #-16]!
        0xaa00_03e0 | rn << 16, // mov x0, xN
        call,                  // bl focus
        0xaa00_03e0 | rd,      // mov xD, x0
        0xa8c1_7bfd,           // ldp x29, x30, [sp], #16
        back,                  // b site+4
    ];
    for (k, c) in code.iter().enumerate() {
        std::ptr::write((cave as *mut u32).add(k), *c);
    }
    crate::platform::os::flush_icache(cave, code.len() * 4);
    std::ptr::write(at, to_cave);
    crate::platform::os::flush_icache(at as usize, 4);
}

/// The place member's offset in the focus actor (from the version's own code).
static PLACE_OFFSET: AtomicUsize = AtomicUsize::new(0);

/// Where the distribution reads the focus actor's place: the actor's own, or the camera's while it has the first position.
#[cfg(nx_runtime)]
unsafe extern "C" fn focus(actor: u64) -> u64 {
    if TAKEN.load(Ordering::Relaxed) {
        PLACE.0.as_ptr() as u64
    } else {
        if RETURNING.load(Ordering::Relaxed) {
            HANDED_OUT.fetch_add(1, Ordering::Relaxed);
        }
        actor + PLACE_OFFSET.load(Ordering::Relaxed) as u64
    }
}

/// The check's new code (the manager to x0, a call to `kept`, the two loads it moved past, and a cbnz in the b.gt's
/// place: the same distance to the same target) and the count's offset in the manager, from the version's own code:
/// `ldr w8, [xN, #off]` (32-bit, unsigned offset) ... `b.gt`.
fn replacement(was: [u32; 6]) -> Option<(Vec<u32>, usize)> {
    let [ldr_count, adrp, ldr_x19, _, ldr_x23, b_gt] = was;
    if ldr_count & 0xffc0_0000 != 0xb940_0000 || b_gt & 0xff00_001f != 0x5400_000c {
        return None;
    }
    const MOV_X0: u32 = 0xaa00_03e0; // orr x0, xzr, xN
    const BL: u32 = 0x9400_0000;
    const CBNZ_W0: u32 = 0x3500_0000;
    let manager = (ldr_count >> 5) & 31;
    let code = vec![MOV_X0 | manager << 16, BL, adrp, ldr_x19, ldr_x23, CBNZ_W0 | (b_gt & 0x00ff_ffe0)];
    Some((code, (((ldr_count >> 10) & 0xfff) * 4) as usize))
}

/// Whether something other than the player places the first one.
#[cfg(nx_runtime)]
unsafe extern "C" fn kept(manager: u64) -> u32 {
    (TAKEN.load(Ordering::Relaxed) || *((manager as usize + COUNT_AT.load(Ordering::Relaxed)) as *const i32) > 0) as u32
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The player's update's check: `ldr w8, [x27, #0x88]; adrp x23; ldr x19, [x27, #0x10]; cmp w8, #0;
    /// ldr x23, [x23, #..]; b.gt #0x68`, as the version has it.
    pub kept: usize,
    pub kept_code: [u32; 6],
    /// The focus place's distribution: the `add xD, xN, #offset` that points at the actor's place, and its code.
    pub focus: usize,
    pub focus_code: u32,
}

#[cfg(test)]
mod tests {
    /// TotK 1.1.2's check gives the code that was written out by hand before (mov x0, x27; cbnz w0, +0x68; +0x88).
    #[test]
    fn totk_1_1_2() {
        let was = [0xb940_8b68, 0xf001_d797, 0xf940_0b73, 0x7100_011f, 0xf941_62f7, 0x5400_034c];
        let (code, at) = super::replacement(was).unwrap();
        assert_eq!(code, vec![0xaa1b_03e0, 0x9400_0000, 0xf001_d797, 0xf940_0b73, 0xf941_62f7, 0x3500_0340]);
        assert_eq!(at, 0x88);
    }
}
