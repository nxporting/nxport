// Profile definition for Mario Kart 8 Deluxe.

use crate::profile::{Game, GameProfile, VersionProfile, MK8D_TITLE_ID};

pub mod enhancements;
pub mod options;
#[cfg(nx_runtime)]
mod v3_0_4;

pub use options::{Options, OptionsPatch};

pub static V3_0_4: VersionProfile = VersionProfile {
    version_string: "3.0.4",
    build_id_prefix: "2452c49bc26ec15904c507a34b6f16ae",
    #[cfg(nx_runtime)]
    install_hooks: Some(v3_0_4::install_hooks),
    #[cfg(not(nx_runtime))]
    install_hooks: None,
    heap_instance_offset: None,
    allocator_pool_offset: None,
    draw_item: None,
    pacing_log: None,
    nvn_coverage: None,
};

/// Mario Kart 8 Deluxe.
#[derive(Debug)]
struct Mk8d;

impl Game for Mk8d {
    #[cfg(any(target_os = "macos", windows))]
    fn option_sections<'a>(&self, s: &'a mut crate::settings::Settings) -> Vec<(&'static str, &'a mut dyn crate::settings::edit::Section)> {
        s.mk8d.sections()
    }

    #[cfg(nx_runtime)]
    fn real_time(&self) -> bool {
        enhancements::step::real_time()
    }
}

pub static PROFILE: GameProfile = GameProfile {
    game: &Mk8d,
    name: "Mario Kart 8 Deluxe",
    short_name: "mk8d",
    title_id: MK8D_TITLE_ID,
    lower_left_window_origin: false,
    compute_has_preamble: true,
    versions: &[V3_0_4],
    shader_dirs: &[],
    options: None,
    platform_options: None,
    presets: &[],
    module_patches: &[],
    #[cfg(nx_runtime)]
    main_thread_tick: Some(enhancements::step::tick),
    #[cfg(not(nx_runtime))]
    main_thread_tick: None,
    mods: &[],
};
