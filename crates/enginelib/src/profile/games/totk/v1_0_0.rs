// Profile and hooks for The Legend of Zelda: Tears of the Kingdom v1.0.0.
// NSO Build ID: 082ce09b06e33a123cb1e2770f5f9147
//
// Frame pacing and game time: frame_time.rs (the pacer at main+0x8f6bec, the time manager's update at main+0x7a83e4).
// Screen shapes: aspect.rs, hud.rs.

use crate::profile::VersionProfile;

use super::enhancements::aspect;
use super::enhancements::frame_time::{self, Sites};

pub static PROFILE: VersionProfile = VersionProfile {
    version_string: "1.0.0",
    build_id_prefix: "082ce09b06e33a123cb1e2770f5f9147",
    #[cfg(nx_runtime)]
    install_hooks: Some(install_v1_0_0_hooks),
    #[cfg(not(nx_runtime))]
    install_hooks: None,
    heap_instance_offset: None,
    allocator_pool_offset: None,
    draw_item: None,
    pacing_log: None,
    nvn_coverage: None,
};

/// The hair and cloth clock (frame_time::cloth): {seconds, ratio} from the clock words instead of factor / 30 and factor.
const CLOTH: [frame_time::ClothSite; 15] = {
    use frame_time::ADRP_TO_CLOTH as ADRP;
    [
        // Inline (twice): ldr s0, 1/30 -> ldr d0; fmul s0, s8, s0 -> fmul v0.2s, v0.2s, v8.s[0];
        // stp s0, s8, [x29, #-0x40] -> stur d0, [x29, #-0x40]
        (0x7b5958, 0xb001_7e08, ADRP),
        (0x7b5960, 0xbd41_a500, 0xfd47_fd00),
        (0x7b5988, 0x1e20_0900, 0x0f88_9000),
        (0x7b598c, 0x2d38_23a0, 0xfc1c_03a0),
        (0x7b6afc, 0x9001_7e08, ADRP),
        (0x7b6b04, 0xbd41_a500, 0xfd47_fd00),
        (0x7b6b28, 0x1e20_0900, 0x0f88_9000),
        (0x7b6b2c, 0x2d38_23a0, 0xfc1c_03a0),
        // Inline (factor in s0): ldr s1, 1/30 -> ldr d1; fmul s1, s0, s1 -> fmul v1.2s, v1.2s, v0.s[0];
        // str s1, [sp, #0x110] -> str d1, [sp, #0x110] (after the ratio's own store at 0x114)
        (0x7f5eac, 0xb001_7c08, ADRP),
        (0x7f5eb4, 0xbd41_a501, 0xfd47_fd01),
        (0x7f5ec4, 0x1e21_0801, 0x0f80_9021),
        (0x7f5ee0, 0xbd01_13e1, 0xfd00_8be1),
        // Before the call at main+0x7b6358 (s2 seconds, s3 ratio): ldr s5, 1/30 -> ldr d5;
        // mov v3.16b, v8.16b -> fmul s3, s8, v5.s[1] (fmul s2, s8, s5 stays)
        (0x7b631c, 0x9001_7e08, ADRP),
        (0x7b6324, 0xbd41_a505, 0xfd47_fd05),
        (0x7b634c, 0x4ea8_1d03, 0x5fa5_9103),
    ]
};

pub static SITES: Sites = Sites {
    lowest: 0xe9a018,
    veto: 0x8f6d74,
    step: 0x7a83f4,
    step_code: frame_time::step_code(0xb001_eda8),           // adrp x8, main+0x455d000
    input: 0x8f68b8,
    input_code: frame_time::input_code(0x9001_e388, 0xf943_5108), // adrp x8, main+0x4566000; ldr x8, [x8, #0x6a0]
    camera_rate: Some((0x1cd3678, 0xc2c)),
    ground_carry: Some((0xce3fe0, 0xf940_0328)), // ldr x8, [x25]
    cloth: Some((0x4666ff8, &CLOTH)), // the last words of the page after .bss
    equip_cooldown: Some((0x6a9834, 0x6a9828)),
    rotate_check: Some((0x20c31d8, 0xf8de28, 0x20c33c8)), // the update main+0x20c31b8 (vtable main+0x44c2258 + 0x110)
    // The map screen's update main+0xf15364: the stick at [x20 + 0x120], the old x in w24.
    map_pan: Some((0xf16b18, frame_time::map_pan_code(0xbd41_2281, 0xbd41_2682, 0x1e27_0300, 0xbd47_3504, 0x9001_4308))),
    gyro_pitch: Some((0x1ce7038, 0xbd44_32c9, 0x1ce6f40)), // the aim update main+0x1ce6eb0; ldr s9, [x22, #0x430]
};

/// Screen shapes other than 16:9: 1.1.2's sites at their 1.0.0 addresses (the code matches apart from pc-relative
/// immediates).
pub static ASPECT_SITES: aspect::Sites = aspect::Sites {
    aspect_const: 0x377ac54,
    ratio: [0x1968c2c, 0x1e5eae8],
    show: [(0x1a8f178, 0x1a8f1a0), (0x1a8e688, 0x1a8e6b0)],
    moved: 0x1a93954,
    floor: [0x12ade60, 0x12ae24c],
    camera: [0xc7e528, 0x1233e78],
    fovy: 0x1a13d1c, // in sead::PerspectiveProjection::setFovy_ (main+0x1a13cdc)
    layout: [0x74f344, 0x40ea8], // in main+0x74f330 and main+0x40e94
    movie: [0x2402770, 0x24027a0], // in the event movie's draw (1.1.2 main+0x247dc40)
};

#[cfg(nx_runtime)]
pub unsafe fn install_v1_0_0_hooks(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    // Screen shapes first, whatever the settings (as 1.1.2).
    crate::profile::libs::nn_ui2d::layout::AT.give(super::UI2D);
    crate::profile::libs::sead::gfx::projection::AT.give(super::SEAD_PROJECTION);
    aspect::install(base, mem_space, &ASPECT_SITES);
    frame_time::install(base, mem_space, &SITES);
    // Mouse aiming reads the camera's angles (installed whatever the settings: the same trampolines at lift and run time).
    super::enhancements::camera_angles::install(base, mem_space);
    if crate::settings::get().totk.enhancements.placement_after_present {
        crate::horizon::vi::pace_to_present("PlacementMgr");
    }
}
