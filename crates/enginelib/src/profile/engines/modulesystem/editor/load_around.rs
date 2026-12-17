// Load around camera: the game's first reference position (the player's) is set to where the camera is, and the player's
// place is kept as the last extra one, so both are loaded. The player's update would set the first one back every frame;
// it does not while a cutscene keeps it, and now while the editor has it either.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::profile::engines::modulesystem::reference_position::ReferencePositions;

/// The player's position (the first), and the extra one the player's place is kept as (the last: the game fills them
/// from the first).
const PLAYER: u64 = 0;
const KEPT: u64 = 3;

/// Whether the editor has the first one, and the player's place before it did.
static TAKEN: AtomicBool = AtomicBool::new(false);
static PLAYERS: Mutex<[f32; 3]> = Mutex::new([0.0; 3]);

/// Has the game load the world around `place` instead of the player, and around where the player was too; or around the
/// player again. On the game's main thread.
pub fn set(place: Option<[f32; 3]>) {
    if place.is_some() && super::freeze::game_goes_elsewhere() {
        return;
    }
    let Some(positions) = ReferencePositions::instance() else { return };
    let mut players = PLAYERS.lock().unwrap();
    match place {
        Some(place) => {
            if !TAKEN.load(Ordering::Relaxed) {
                let Some(player) = positions.try_get(PLAYER) else { return };
                *players = player;
                TAKEN.store(true, Ordering::Relaxed);
            }
            positions.set(place, PLAYER);
            positions.set_extra(*players, KEPT);
        }
        None if TAKEN.swap(false, Ordering::Relaxed) => {
            positions.set(*players, PLAYER);
            positions.clear_extra(KEPT);
        }
        None => {}
    }
}

/// Between two frames: another place is loaded around the player.
fn update() {
    if TAKEN.load(Ordering::Relaxed) && super::freeze::game_goes_elsewhere() {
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
    crate::profile::game_thread::each_frame(update);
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
