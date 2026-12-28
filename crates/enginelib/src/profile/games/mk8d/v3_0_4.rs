// Mario Kart 8 Deluxe 3.0.4 (main offsets).
//
// KartVehicleBody (main+0x180ffc, the position's writer, called each frame for every kart) keeps the speed along the
// kart's forward axis at body+0x37c and adds the extra velocities at body+0x350.. and +0x35c.. . Its speed update
// (main+0x183980) changes the speed by terms each frame (the other writers of the speed, main+0x180ed8, 0x180f1c, 0x182284,
// 0x18521c, 0x1853dc, 0x18553c, 0x186ce8, run on events (collisions, respawns, steering) except main+0x182284, which stores each
// frame's smoothing and is scaled).

use super::site::{self, Site, Word};
use super::step::{self, site as hook};

// The displacement the position gets (main+0x180ffc: the vector at sp+8, after the clamp against the body's speed limit
// at main+0x1814b4..0x181508): the game's `fmov s0, w23`, which starts adding it, runs after the hook.
const DISPLACEMENT_AT: usize = 0x18150c;
const FMOV_S0_W23: u32 = 0x1e27_02e0;
const LDR_S8_SPEED: u32 = 0xbd43_7e68;
const LDP_D9_D8: u32 = 0x6d42_23e9;
const STR_W8_SPEED: u32 = 0xb903_7e68;

static SITES: [Site; 4] = [
    Site { at: DISPLACEMENT_AT, word: FMOV_S0_W23, when: Word::After, id: step::DISPLACEMENT },
    // The speed update (main+0x183980): from its first read of the speed to its epilogue.
    Site { at: 0x1839ac, word: LDR_S8_SPEED, when: Word::Before, id: step::SPEED_ENTER },
    Site { at: 0x183c3c, word: LDP_D9_D8, when: Word::After, id: step::SPEED_LEAVE },
    // The speed's smoothing (main+0x181f9c): its store runs after the hook has blended x8 with the old speed.
    Site { at: 0x182284, word: STR_W8_SPEED, when: Word::After, id: step::SPEED_SET },
];

/// # Safety
/// `base` is the running game's main.
pub unsafe fn install_hooks(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    if !crate::settings::get().mk8d.enhancements.variable_frame_rate {
        return;
    }
    match site::install(base, mem_space, &SITES, crate::hle!(hook(_, _))) {
        Ok(()) => {
            step::set_active(true);
            step::tick();
            println!("[+] Frame rate: the karts step by the frame time above 60 fps");
        }
        Err(e) => println!("[!] Frame rate: {e}; the game stays at 60 fps"),
    }
}
