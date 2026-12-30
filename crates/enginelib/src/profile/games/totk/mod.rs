// Profile definition for The Legend of Zelda: Tears of the Kingdom.

pub mod enhancements;
#[cfg(nx_runtime)]
pub mod npc_names;
pub mod options;
pub mod mods;
#[cfg(nx_runtime)]
pub mod component;
#[cfg(nx_runtime)]
pub mod scene;
#[cfg(nx_runtime)]
pub mod wm;
pub mod v1_0_0;
pub mod v1_1_2;

pub use options::{Options, OptionsPatch};

/// Where the game's sead keeps a PerspectiveProjection's members (1.0.0 and 1.1.2).
pub const SEAD_PROJECTION: crate::profile::libs::sead::gfx::projection::At =
    crate::profile::libs::sead::gfx::projection::At { dirty: 0x8, fovy: 0xa0, aspect: 0xb0, near: 0x98, far: 0x9c, made_of: 0x98..0xbc };

/// Where the game's nn::ui2d keeps a layout's and a pane's members (1.0.0 and 1.1.2).
pub const UI2D: crate::profile::libs::nn_ui2d::layout::At = crate::profile::libs::nn_ui2d::layout::At {
    layout_root: 0x18,
    layout_name: 0x30,
    layout_size: 0x28,
    pane_translate: 0x30,
    pane_scale: 0x48,
    pane_flags: 0x58,
    pane_name: 0xb0,
    pane_children: 0x20,
    pane_size: None,
    anim_list: Some((0x8, 0x8, 0x18)),
};

/// The development switches: the HUD, the weather and blood moons as the game's own would have them.
#[cfg(nx_runtime)]
pub static DEBUG_SWITCHES: &[crate::profile::Switch] = &[
    crate::profile::Switch { label: "HUD", get: crate::profile::engines::modulesystem::engine::ui::hud_switch::shown, set: crate::profile::engines::modulesystem::engine::ui::hud_switch::show, editing: false, remember: None },
    crate::profile::Switch { label: "Weather", get: wm::weather::own, set: wm::weather::set_own, editing: false, remember: None },
    crate::profile::Switch { label: "Blood moons", get: wm::blood_moon::allowed, set: wm::blood_moon::allow, editing: false, remember: Some(wm::blood_moon::remember) },
];

use crate::profile::{Game, GameProfile, MenuOption};

fn options() -> crate::settings::SettingsPatch {
    let mut s = crate::settings::SettingsPatch::default();
    // TotK's movie player shows one movie frame per draw: at the unlocked frame rate movies would play too fast.
    s.graphics.movie_frame_pacing = Some(true);
    // Terrain decals that sample their own G-buffer pixel read it from the tile instead of ending the pass, so far fewer
    // passes are broken off for them. Overlapping decals then see each other's writes, as in Ryujinx.
    s.graphics.tile_feedback = Some(true);
    s
}

/// Tears of the Kingdom.
#[derive(Debug)]
struct Totk;

impl Game for Totk {
    #[cfg(any(target_os = "macos", windows))]
    fn option_sections<'a>(&self, s: &'a mut crate::settings::Settings) -> Vec<(&'static str, &'a mut dyn crate::settings::edit::Section)> {
        s.totk.sections()
    }

    #[cfg(nx_runtime)]
    fn real_time(&self) -> bool {
        enhancements::frame_time::real_time()
    }

    fn stretches_step(&self) -> bool {
        true
    }

    #[cfg(nx_runtime)]
    fn debug_switches(&self) -> &'static [crate::profile::Switch] {
        DEBUG_SWITCHES
    }

    fn rendered_aspect(&self) -> Option<f64> {
        enhancements::aspect::rendered_aspect()
    }

    fn presented_aspect(&self) -> Option<f64> {
        enhancements::aspect::presented_aspect()
    }

    fn renders_screen_shape(&self) -> bool {
        crate::settings::get().totk.enhancements.dynamic_aspect_ratio && enhancements::aspect::installed()
    }

    fn screen_aspect_changed(&self, aspect: f64) {
        enhancements::aspect::set_aspect(aspect)
    }

    fn menu_options(&self) -> Vec<MenuOption> {
        vec![MenuOption::VariableFrameRate, MenuOption::DynamicAspectRatio, MenuOption::ExactMouseAim]
    }
}

pub const TITLE_ID: u64 = 0x0100_F2C0_115B_6000;

pub static PROFILE: GameProfile = GameProfile {
    game: &Totk,
    name: "The Legend of Zelda: Tears of the Kingdom",
    short_name: "totk",
    title_id: TITLE_ID,
    lower_left_window_origin: false,
    compute_has_preamble: true,
    versions: &[v1_0_0::PROFILE, v1_1_2::PROFILE],
    shader_dirs: &["Shader", "Effect", "UI", "Lib"],
    options: Some(options),
    platform_options: None,
    presets: &[
        ("Mac", include_str!("presets/Mac.toml")),
        ("iPad", include_str!("presets/iPad.toml")),
        ("iPhone 12-16 & 16e", include_str!("presets/iPhone 12-16 & 16e.toml")),
        ("iPhone 16 Pro & Pro Max", include_str!("presets/iPhone 16 Pro & Pro Max.toml")),
        ("iPhone SE", include_str!("presets/iPhone SE.toml")),
    ],
    module_patches: &[mods::ultracam::patch, enhancements::camera_ease::patch],
    main_thread_tick: None,
    mods: &[],
};
