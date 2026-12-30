// What the editor's own windows read of TotK 1.1.2: the main view, the systems' settings and pauses.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;
use crate::profile::games::totk;
#[cfg(nx_native)]
use super::model;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    modulesystem::editor::main_view::install(base, mem_space, modulesystem::editor::main_view::At {
        context_frame: 0x28,
        frame_scene: 0x1ec0,
        scene_views: 0x8,
        scene_records: 0x10,
        record_depth: 0x420,
        record_viewport: 0x60,
        place_offset: 0x0,
        place_pool: 0x8,
        pass: 0x96e6fc,
        call: 0x9529fc,
    });
    // What the systems' own steps ask the pause about: Attention main+0xa57ed0, Perception main+0x191453c, Effect
    // main+0xc232b8 and GameEffect main+0xb8722c, Sound main+0x9b1ad8 and GameSound main+0x125bdfc, GameBalance
    // main+0xbc0934; the chemistry world's main+0xa3a7c0.
    modulesystem::editor::systems::STOPS.give(&[
        (0x42e00b8, c"Custom_Chemical"),
        (0x42e47f0, c"Custom_EffectSystem"),
        (0x42efe98, c"Custom_AttentionSystem"),
        (0x4353a58, c"Custom_GameBalance"),
        (0x4384258, c"Custom_PerceptionCalc"),
        (0x43c33c0, c"Custom_SoundPauseAll"),
        (0x4600ec0, c"Custom_EffectSystem"),
        (0x4609d10, c"Custom_SoundPauseAll"),
    ]);
    // The parameter files the systems keep: special powers in the static main+0x46aa7d0 (read at each use, main+0xac5fc4),
    // combining in its module (main+0xf8fc80), game balance in the statics main+0x46abf50 (main+0xbc443c) and, for battle,
    // main+0x46abf48 (main+0x158e39c), game effects in main+0x4696cd8 (main+0xb8d8f4 reads the cloud colours). Chemistry and the
    // effects' limiter copy theirs (copied_params).
    use modulesystem::editor::systems::{File, Settings};
    modulesystem::editor::systems::SETTINGS.give(&[
        Settings { class: 0x42e00b8, file: File::Named(super::copied_params::CHEMICAL_WORLD) },
        Settings { class: 0x434b208, file: File::Static { global: 0x46aa7d0, steps: &[0x5118] } },
        Settings { class: 0x42e2910, file: File::Module(&[0x1df0]) },
        Settings { class: 0x4353a58, file: File::Static { global: 0x46abf50, steps: &[] } },
        Settings { class: 0x4353a58, file: File::Static { global: 0x46abf48, steps: &[0x4500] } },
        Settings { class: 0x42e47f0, file: File::Static { global: 0x4696cd8, steps: &[0x9de8] } },
        Settings { class: 0x4600ec0, file: File::Named(super::copied_params::EFFECT_LIMITER) },
    ]);
    super::copied_params::install();
    modulesystem::editor::debug_draw::install();
    #[cfg(nx_native)]
    modulesystem::editor::depths_light::LIGHT.give(modulesystem::editor::depths_light::DepthsLight {
        shown: model::lit_areas_shown,
        set: model::show_lit_areas,
    });
    totk::npc_names::install(totk::npc_names::At { name_of: 0xcfe800 });
    modulesystem::editor::reset::RESET.give(modulesystem::gmd::game_data_mgr::reset_gimmick);
    modulesystem::editor::picking::install();
    modulesystem::editor::install(totk::npc_names::known_as);
    #[cfg(any(target_os = "macos", target_os = "ios", windows))]
    modulesystem::editor::ui::register();
}
