// Load around camera: the game's first reference position (the player's) is set to where the camera is, and the player's
// place is kept as the last extra one, so both are loaded. The player's update would set the first one back every frame;
// it does not while a cutscene keeps it, and now while the editor has it either.

use std::sync::atomic::{AtomicBool, Ordering};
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
// (a count at x27 + 0x88), now also skips it while the editor has it.

/// Sets this up for the game, before its code runs.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, at: At) {
    let (site, was) = (at.kept, at.kept_code);
    const MOV_X0_X27: u32 = 0xaa1b_03e0;
    const BL: u32 = 0x9400_0000;
    const CBNZ_W0_68: u32 = 0x3500_0340;
    let [_, adrp, ldr_x19, _, ldr_x23, _] = was;
    let code = vec![MOV_X0_X27, BL, adrp, ldr_x19, ldr_x23, CBNZ_W0_68];
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, site, &was, code, 1, crate::hle!(kept(_))) {
        println!("[!] Reference position: main+{site:#x}: {e}");
        return;
    }
    crate::profile::game_thread::each_frame(update);
}

/// Whether something other than the player places the first one.
#[cfg(nx_runtime)]
unsafe extern "C" fn kept(manager: u64) -> u32 {
    (TAKEN.load(Ordering::Relaxed) || *((manager + 0x88) as *const i32) > 0) as u32
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The player's update's check: `ldr w8, [x27, #0x88]; adrp x23; ldr x19, [x27, #0x10]; cmp w8, #0;
    /// ldr x23, [x23, #..]; b.gt #0x68`, as the version has it.
    pub kept: usize,
    pub kept_code: [u32; 6],
}
