// Profile definition for Splatoon 3.

use crate::profile::{GameKind, GameProfile, VersionProfile, SPLATOON3_TITLE_ID};

#[cfg(nx_runtime)]
mod camera_module;
pub mod gear_holder;
pub mod hud;
pub mod locator_info;
pub mod player_custom_part;
pub mod sequence_interrupt;
pub mod scene_mgr;
#[cfg(nx_runtime)]
pub mod schedule;
#[cfg(nx_runtime)]
mod v1_0_0;

pub static V1_0_0: VersionProfile = VersionProfile {
    version_string: "1.0.0",
    build_id_prefix: "19fe149d2955756c21eef824f9c7d966",
    #[cfg(nx_runtime)]
    install_hooks: Some(v1_0_0::install_hooks),
    #[cfg(not(nx_runtime))]
    install_hooks: None,
    heap_instance_offset: None,
    allocator_pool_offset: None,
    draw_item: None,
    pacing_log: None,
};

fn options() -> crate::settings::SettingsPatch {
    let mut s = crate::settings::SettingsPatch::default();
    // nn::font's TextureCache (1.0.0 main+0x8502e0: a glyph's width) keeps one nn::fontll::ScalableFontEngine per core,
    // chosen by nn::os::GetCurrentCoreNumber, and sets its font, scale and glyph without a lock. ModuleSystemWorker1 and
    // SceneLowPriority are both on core 1: run at once they share that engine and one finds no font set (sdk
    // FSS_set_scale / FSS_get_advance reading null) at boot. The console never runs threads of one core at once.
    s.guest.guest_cores = Some(true);
    s
}

pub static PROFILE: GameProfile = GameProfile {
    kind: GameKind::Splatoon3,
    name: "Splatoon 3",
    short_name: "splatoon3",
    title_id: SPLATOON3_TITLE_ID,
    lower_left_window_origin: false,
    compute_has_preamble: true,
    versions: &[V1_0_0],
    shader_dirs: &[],
    options: Some(options),
    platform_options: None,
    presets: &[],
    module_patches: &[],
    main_thread_tick: None,
    mods: &[],
};

/// The title's development switches (the menu bar's Debug menu).
#[cfg(nx_runtime)]
pub static DEBUG_SWITCHES: &[crate::profile::Switch] = &[crate::profile::Switch {
    label: "HUD",
    get: crate::profile::engines::modulesystem::hud_switch::shown,
    set: crate::profile::engines::modulesystem::hud_switch::show,
    editing: false,
}];

/// Where a version keeps gsys::SystemTask's render sizes: the static holding the task (the game's own, set when its
/// root task creates the renderer) and the base size of the 3D render buffer (i32 x2).
pub struct SystemTaskAt {
    pub instance: usize,
    pub base_size: u64,
}

pub static SYSTEM_TASK_AT: crate::profile::given::Given<SystemTaskAt> = crate::profile::given::Given::new();

/// The size the 3D scene renders at: the base size of gsys::SystemTask's 3D render buffer, known from the start (the
/// game's dynamic resolution renders below it inside the buffer); once a scene is live, its main view's frame buffer
/// (the plaza and stages: 1920x1080).
pub fn scene_size() -> Option<(u32, u32)> {
    if let Some(size) = crate::profile::libs::gsys::SceneSlots::instance()
        .and_then(|slots| slots.scenes().into_iter().find_map(|(_, scene)| scene.frame_buffer_size(0)))
    {
        return Some(size);
    }
    let at = SYSTEM_TASK_AT.get()?;
    let task = crate::guest::memory::read_u64(crate::profile::given::in_main(at.instance)).filter(|&t| t != 0)?;
    let (w, h) = (crate::guest::memory::read_u32(task + at.base_size)?, crate::guest::memory::read_u32(task + at.base_size + 4)?);
    (w >= 1 && h >= 1).then_some((w, h))
}
