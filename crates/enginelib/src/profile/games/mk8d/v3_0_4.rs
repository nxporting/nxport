// Mario Kart 8 Deluxe 3.0.4 (main offsets).
//
// KartVehicleBody (main+0x180ffc, the position's writer, called each frame for every kart) keeps the speed along the
// kart's forward axis at body+0x37c and adds the extra velocities at body+0x350.. and +0x35c.. . Its speed update
// (main+0x183980) changes the speed by terms each frame (the other writers of the speed, main+0x180ed8, 0x180f1c, 0x182284,
// 0x18521c, 0x1853dc, 0x18553c, 0x186ce8, run on events (collisions, respawns, steering) except main+0x182284, which stores each
// frame's smoothing and is scaled).

use super::enhancements::site::{self, Site, Word};
use super::enhancements::step::{self, site as hook};

// The displacement the position gets (main+0x180ffc: the vector at sp+8, after the clamp against the body's speed limit
// at main+0x1814b4..0x181508): the game's `fmov s0, w23`, which starts adding it, runs after the hook.
const DISPLACEMENT_AT: usize = 0x18150c;
const FMOV_S0_W23: u32 = 0x1e27_02e0;
const LDR_S8_SPEED: u32 = 0xbd43_7e68;
const LDP_D9_D8: u32 = 0x6d42_23e9;
const STR_W8_SPEED: u32 = 0xb903_7e68;

// The race's frame counters. The race checker's calc (main+0x878ca0) adds one to its frames in the state (+0x44) and, from
// state 5, to its frames in the race (+0x48): the countdown and the race's phases are thresholds on them. Stopwatch
// increments (main+0x87ab30 counting up, main+0x87aa7c down) are the frames the race clock reads (time = frames * 1000 / 60).
const ADD_W8_1: u32 = 0x1100_0508;
const ADD_W9_1: u32 = 0x1100_0529;
const SUB_W8_1: u32 = 0x5100_0508;

// The goal line's crossing within the step (main+0x88072c, called from the kart checker's calc at main+0x87d89c): the first of 17
// 0.06-step extrapolations of the kart's movement that is past the line, returned as `mov w0, w20`; the caller makes it a RaceTime
// (milliseconds) added to the stopwatch's time.
const MOV_W0_W20: u32 = 0x2a14_03e0;

// The kart's own frame counters: `add / sub / subs w, w, #1` on a field of the vehicle (KartVehicle, in its state machine
// main+0x172ab0 and the functions it calls, and its jump action main+0x173160) or of the body (KartVehicleBody, in its move step
// main+0x181b7c), and the same kind in the objects the vehicle runs (the reaction timers main+0x179034.., kart modules main+0x17a430..0x17e3cc).
// The two saturating counts (`csinc` at main+0x1848fc, 0x18a408: the count up to 10000) take the count in the word. Each runs once per step in code of its own. The hook counts on the steps that complete a console frame.
pub struct Counter {
    pub at: usize,
    pub word: u32,
}

pub static COUNTERS: [Counter; 53] = [
    Counter { at: 0x172b1c, word: 0x11000508 },
    Counter { at: 0x172d80, word: 0x71000508 },
    Counter { at: 0x172e4c, word: 0x71000529 },
    Counter { at: 0x172ef8, word: 0x51000529 },
    Counter { at: 0x172f1c, word: 0x1100052a },
    Counter { at: 0x172f90, word: 0x71000508 },
    Counter { at: 0x172fa0, word: 0x71000508 },
    Counter { at: 0x172fb0, word: 0x71000508 },
    Counter { at: 0x172fc0, word: 0x71000508 },
    Counter { at: 0x172fe8, word: 0x71000508 },
    Counter { at: 0x1730f8, word: 0x71000508 },
    Counter { at: 0x173108, word: 0x71000508 },
    Counter { at: 0x17317c, word: 0x71000508 },
    Counter { at: 0x1731c8, word: 0x1100054a },
    Counter { at: 0x173284, word: 0x71000508 },
    Counter { at: 0x1762f0, word: 0x11000508 },
    Counter { at: 0x1762f8, word: 0x51000508 },
    Counter { at: 0x176490, word: 0x7100050a },
    Counter { at: 0x1769d0, word: 0x11000508 },
    Counter { at: 0x176c68, word: 0x11000528 },
    Counter { at: 0x176dcc, word: 0x51000508 },
    Counter { at: 0x181d00, word: 0x71000508 },
    Counter { at: 0x181fa4, word: 0x71000508 },
    Counter { at: 0x181fd8, word: 0x11000508 },
    Counter { at: 0x18352c, word: 0x71000508 },
    Counter { at: 0x18a708, word: 0x71000508 },
    Counter { at: 0x18a750, word: 0x71000508 },
    Counter { at: 0x18a954, word: 0x11000509 },
    Counter { at: 0x18490c, word: 0x11000528 },
    Counter { at: 0x18a414, word: 0x11000528 },
    Counter { at: 0x179034, word: 0x51000529 },
    Counter { at: 0x17909c, word: 0x51000529 },
    Counter { at: 0x1790ac, word: 0x71000529 },
    Counter { at: 0x1790c0, word: 0x71000529 },
    Counter { at: 0x1790d4, word: 0x71000529 },
    Counter { at: 0x1790e8, word: 0x71000529 },
    Counter { at: 0x1790fc, word: 0x71000529 },
    Counter { at: 0x179110, word: 0x71000529 },
    Counter { at: 0x179124, word: 0x71000529 },
    Counter { at: 0x179138, word: 0x71000529 },
    Counter { at: 0x17914c, word: 0x71000529 },
    Counter { at: 0x179160, word: 0x71000529 },
    Counter { at: 0x1791cc, word: 0x51000508 },
    Counter { at: 0x17a430, word: 0x71000508 },
    Counter { at: 0x17a5a4, word: 0x71000508 },
    Counter { at: 0x17b3e0, word: 0x71000529 },
    Counter { at: 0x17badc, word: 0x11000508 },
    Counter { at: 0x17ccac, word: 0x1100054a },
    Counter { at: 0x17d288, word: 0x11000529 },
    Counter { at: 0x17e314, word: 0x11000508 },
    Counter { at: 0x17e3cc, word: 0x1100054a },
    Counter { at: 0x1848fc, word: 0x1a8aa58a },
    Counter { at: 0x18a408, word: 0x1a8ba5ab },
];

// The vehicle's float ramps that add a literal per step (`x += c`, then a clamp) after the literal's load: the state machine's (main+0x172ab0)
// +0x1dc, +0x228, +0x220, +0x2a4, and the functions it calls: +0x1f0, +0x294, +0x338, +0x214, +0x210, +0x1c4. The hook scales the loaded
// register by the step. `reg` is the register the word loads.
pub struct Ramp {
    pub at: usize,
    pub word: u32,
    pub reg: u32,
    pub kind: Kind,
}

/// How a ramp's loaded value changes by the step: a per-step addend is scaled; the rate `a` of an approach `x += (t - x) * a` becomes
/// 1 - (1 - a)^step (the immediate 0.5 of an fmov replaces the word).
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Add,
    Approach,
    HalfApproach,
}

pub static RAMPS: [Ramp; 17] = [
    Ramp { at: 0x1725d0, word: 0xbd430501, reg: 1, kind: Kind::Add },
    Ramp { at: 0x172b40, word: 0xbd4d4d21, reg: 1, kind: Kind::Add },
    Ramp { at: 0x172d94, word: 0xbd4d2d01, reg: 1, kind: Kind::Add },
    Ramp { at: 0x172de0, word: 0xbd430501, reg: 1, kind: Kind::Add },
    Ramp { at: 0x172eac, word: 0xbd430521, reg: 1, kind: Kind::Add },
    Ramp { at: 0x17479c, word: 0xbd408101, reg: 1, kind: Kind::Add },
    Ramp { at: 0x174b04, word: 0xbd408101, reg: 1, kind: Kind::Add },
    Ramp { at: 0x176598, word: 0xbd4d5101, reg: 1, kind: Kind::Add },
    Ramp { at: 0x1765e0, word: 0xbd4d4d01, reg: 1, kind: Kind::Add },
    Ramp { at: 0x1766d0, word: 0xbd4da501, reg: 1, kind: Kind::Add },
    Ramp { at: 0x1768f0, word: 0xbd408101, reg: 1, kind: Kind::Add },
    Ramp { at: 0x176b34, word: 0xbd4d5101, reg: 1, kind: Kind::Add },
    Ramp { at: 0x176be0, word: 0xbc695941, reg: 1, kind: Kind::Add },
    Ramp { at: 0x176de8, word: 0xbd408101, reg: 1, kind: Kind::Add },
    Ramp { at: 0x177054, word: 0xbd4e3501, reg: 1, kind: Kind::Add },
    Ramp { at: 0x181d1c, word: 0xbd4d7902, reg: 2, kind: Kind::Approach },
    Ramp { at: 0x172e60, word: 0x1e2c1002, reg: 2, kind: Kind::HalfApproach },
];

// The `+0x220` ramp's approach `x += (1 - x) * 0.5` is main+0x172e60 (the 0.5 is an immediate). The body's +0x378 (main+0x181d00, the
// control input's smoothing `x += (input - x) * a`) loads its rate a at main+0x181d1c.

// gsys ModelAutoAnimation's update (main+0x6a5044) multiplies the animation's rate (the word at +0x30, loaded here) by the step the
// caller passes, 1.0 per console frame, and adds the product to the animation's frame.
const LDR_S1_RATE: u32 = 0xbd40_3261;

// gear::ItemObjBase's per-step calc (main+0x11c28: movement, state, timers of one item object; its caller main+0x11304 is the item
// object's calc and the item owner's button input is another object's). The word at its entry.
const SUB_SP_60: u32 = 0xd101_83ff;

static SITES: [Site; 11] = [
    Site { at: 0x11c28, word: SUB_SP_60, when: Word::Skip, id: step::ITEM_CALC },
    Site { at: 0x6a5074, word: LDR_S1_RATE, when: Word::Before, id: step::ANIMATION_RATE },
    Site { at: 0x880878, word: MOV_W0_W20, when: Word::Replaced, id: step::LAP_INTERVAL },
    Site { at: 0x878cc8, word: ADD_W8_1, when: Word::Replaced, id: step::CHECKER_FRAMES },
    Site { at: 0x878ce8, word: ADD_W9_1, when: Word::Replaced, id: step::CHECKER_RACE_FRAMES },
    Site { at: 0x87ab3c, word: ADD_W8_1, when: Word::Replaced, id: step::STOPWATCH_UP },
    Site { at: 0x87aa84, word: SUB_W8_1, when: Word::Replaced, id: step::STOPWATCH_DOWN },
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
    let mut sites: Vec<Site> = SITES.iter().map(|s| Site { at: s.at, word: s.word, when: s.when, id: s.id }).collect();
    for (k, r) in RAMPS.iter().enumerate() {
        let when = if r.kind == Kind::HalfApproach { Word::Replaced } else { Word::Before };
        sites.push(Site { at: r.at, word: r.word, when, id: step::RAMP + k as u32 });
    }
    for (k, c) in COUNTERS.iter().enumerate() {
        sites.push(Site { at: c.at, word: c.word, when: Word::Replaced, id: step::COUNTER + k as u32 });
    }
    match site::install(base, mem_space, &sites, crate::hle!(hook(_, _))) {
        Ok(()) => {
            step::set_active(true);
            step::tick();
            println!("[+] Frame rate: the karts step by the frame time above 60 fps");
        }
        Err(e) => println!("[!] Frame rate: {e}; the game stays at 60 fps"),
    }
}
