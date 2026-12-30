// Profile definition for Super Mario Bros. Wonder.

use crate::profile::{game::Other, GameProfile, VersionProfile};

pub static V1_0_0: VersionProfile = VersionProfile {
    version_string: "1.0.0",
    build_id_prefix: "b37398a1b68747b7a51968433515cb8c",
    install_hooks: None,
    heap_instance_offset: None,
    allocator_pool_offset: None,
    draw_item: None,
    pacing_log: None,
    nvn_coverage: None,
};

pub const TITLE_ID: u64 = 0x0100_1510_0B51_4000;

pub static PROFILE: GameProfile = GameProfile {
    game: &Other,
    name: "Super Mario Bros. Wonder",
    short_name: "wonder",
    title_id: TITLE_ID,
    lower_left_window_origin: false,
    compute_has_preamble: true,
    versions: &[V1_0_0],
    shader_dirs: &["Shader", "Lib", "Effect", "UI", "Layout", "Model"],
    options: None,
    platform_options: None,
    presets: &[],
    module_patches: &[],
    main_thread_tick: None,
    mods: &[],
};
