// Profile definition for Silver Pines (Unity 6000.3, IL2CPP).

use crate::profile::{game::Other, GameProfile, VersionProfile};

pub static V1_0_0: VersionProfile = VersionProfile {
    version_string: "1.0.0",
    build_id_prefix: "91046036f8850de3ec306056fcc6ba12",
    install_hooks: None,
    heap_instance_offset: None,
    allocator_pool_offset: None,
    draw_item: None,
    pacing_log: None,
    nvn_coverage: None,
};

pub const TITLE_ID: u64 = 0x0100_D5B0_2684_4000;

pub static PROFILE: GameProfile = GameProfile {
    game: &Other,
    name: "Silver Pines",
    short_name: "silverpines",
    title_id: TITLE_ID,
    lower_left_window_origin: false,
    compute_has_preamble: true,
    versions: &[V1_0_0],
    shader_dirs: &[],
    options: Some(options),
    platform_options: None,
    presets: &[],
    module_patches: &[],
    main_thread_tick: None,
    mods: crate::profile::bundled::SILVER_PINES,
};

fn options() -> crate::settings::SettingsPatch {
    let mut s = crate::settings::SettingsPatch::default();
    // Off until the player turns it on (the Unity menu's Texture Size changes the size while the game runs).
    s.files.disabled_mods = Some(vec!["Full-size textures at launch".into()]);
    s
}
