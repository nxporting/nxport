// Profile definition for Kirby and the Forgotten Land.

use crate::profile::{game::Other, GameProfile, VersionProfile};

pub static V1_0_0: VersionProfile = VersionProfile {
    version_string: "1.0.0",
    build_id_prefix: "a6ce40dc3aedb1becacd2f1ff4515307",
    install_hooks: None,
    heap_instance_offset: None,
    allocator_pool_offset: None,
    draw_item: None,
    pacing_log: None,
    nvn_coverage: None,
};

pub const TITLE_ID: u64 = 0x0100_4D30_0C5A_E000;

pub static PROFILE: GameProfile = GameProfile {
    game: &Other,
    name: "Kirby and the Forgotten Land",
    short_name: "kirby",
    title_id: TITLE_ID,
    lower_left_window_origin: true,
    compute_has_preamble: false,
    versions: &[V1_0_0],
    shader_dirs: &["shader", "gfx", "ptcl", "lyt"],
    options: None,
    platform_options: None,
    presets: &[],
    module_patches: &[],
    main_thread_tick: None,
    mods: &[],
};
