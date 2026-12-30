// Profile definition for Splatoon 3.

use crate::profile::libs::sead::gfx::projection_aspect;
use crate::profile::{Game, GameProfile, VersionProfile};

pub mod enhancements;
pub mod game;
pub mod spl;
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
    nvn_coverage: None,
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

/// Splatoon 3.
#[derive(Debug)]
struct Splatoon3;

impl Game for Splatoon3 {
    #[cfg(nx_runtime)]
    fn debug_switches(&self) -> &'static [crate::profile::Switch] {
        DEBUG_SWITCHES
    }

    #[cfg(nx_runtime)]
    fn debug_scenes(&self) -> &'static [&'static str] {
        spl::scene_mgr::stages()
    }

    #[cfg(nx_runtime)]
    fn walk_stage(&self, scene: &'static str) -> bool {
        spl::scene_mgr::walk_stage(scene)
    }

    fn rendered_aspect(&self) -> Option<f64> {
        projection_aspect::rendered_aspect()
    }

    /// As TotK's setting says, where the hook is in.
    fn renders_screen_shape(&self) -> bool {
        crate::settings::get().totk.enhancements.dynamic_aspect_ratio && projection_aspect::installed()
    }

    fn screen_aspect_changed(&self, aspect: f64) {
        projection_aspect::set_aspect(aspect)
    }

    fn reports_scene_size(&self) -> bool {
        true
    }

    fn scene_size(&self) -> Option<(u32, u32)> {
        scene_size()
    }
}

pub const TITLE_ID: u64 = 0x0100_C250_0FC2_0000;

pub static PROFILE: GameProfile = GameProfile {
    game: &Splatoon3,
    name: "Splatoon 3",
    short_name: "splatoon3",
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
    mods: &[],
};

/// The title's development switches (the menu bar's Debug menu).
#[cfg(nx_runtime)]
pub static DEBUG_SWITCHES: &[crate::profile::Switch] = &[crate::profile::Switch {
    label: "HUD",
    get: crate::profile::engines::modulesystem::engine::ui::hud_switch::shown,
    set: crate::profile::engines::modulesystem::engine::ui::hud_switch::show,
    editing: false,
    remember: None,
}];

/// Where a version keeps the sizes of its 3D render buffer: gsys::SystemTask's base size (i32 x2, in the task the game's
/// static holds) and the dynamic resolution's frame scale (gsys::GPUStressAnalyzer, embedded in the object its static
/// holds: enabled by a flag bit, a count and array of per-context entries each holding the scale, the current context's
/// index).
pub struct RenderSizeAt {
    pub task: usize,
    pub base_size: u64,
    pub stress: usize,
    pub analyzer: u64,
    pub analyzer_flags: u64,
    pub analyzer_current: u64,
    pub analyzer_count: u64,
    pub analyzer_entries: u64,
    pub entry_size: u64,
    pub entry_scale: u64,
}

pub static RENDER_SIZE_AT: crate::profile::given::Given<RenderSizeAt> = crate::profile::given::Given::new();

/// The size the 3D scene renders at: the base size of the task's 3D buffer times the frame scale of the analyzer's
/// current context while it is enabled, truncated per axis, as gsys::RenderBufferContext::update sizes the buffer. Known
/// from boot (the targets are made before any scene exists).
pub fn scene_size() -> Option<(u32, u32)> {
    use crate::guest::memory::{read_u32, read_u64};
    use crate::profile::given::in_main;
    let at = RENDER_SIZE_AT.get()?;
    let task = read_u64(in_main(at.task)).filter(|&t| t != 0)?;
    let (w, h) = (read_u32(task + at.base_size)?, read_u32(task + at.base_size + 4)?);
    let mut scale = 1.0f32;
    let analyzer = read_u64(in_main(at.stress)).filter(|&o| o != 0)? + at.analyzer;
    if read_u32(analyzer + at.analyzer_flags)? & 1 != 0 {
        let (current, count) = (read_u32(analyzer + at.analyzer_current)? as u64, read_u32(analyzer + at.analyzer_count)? as u64);
        let entries = read_u64(analyzer + at.analyzer_entries)?;
        // The game's own index: the entry at `current` if the array has that many, else the first.
        let entry = entries + if count > current { current * at.entry_size } else { 0 };
        scale = f32::from_bits(read_u32(entry + at.entry_scale)?);
    }
    let (w, h) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
    (w >= 1 && h >= 1).then_some((w, h))
}
