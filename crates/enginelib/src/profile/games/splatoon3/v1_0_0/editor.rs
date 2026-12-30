// What the editor's own windows read: the main view, new stages. Where Splatoon 3 1.0.0 keeps them.

use crate::guest::loader::GuestMemorySpace;
use crate::profile::engines::modulesystem;
use crate::profile::games::splatoon3;

pub(super) unsafe fn install(base: usize, mem_space: &mut GuestMemorySpace) {
    // The world is drawn in one forward pass into the model scene's render buffer, bound with its viewport by one
    // helper (render step, draw context).
    modulesystem::editor::main_view::install_render_step(base, mem_space, modulesystem::editor::main_view::StepAt {
        bind: 0x36b53cc,
        calls: &[0x36cd0cc, 0x36cdbd0, 0x36cdbdc, 0x36cdf3c, 0x36ce114, 0x36ce1a8, 0x36ce49c, 0x36ce4a8],
        step_buffer: 0x520,
        step_viewport: 0x528,
        buffer_virtual: 0x8,
        buffer_physical: 0x10,
        buffer_depth: 0x60,
        target_place: 0x8,
        place_offset: 0x0,
        place_pool: 0x8,
        viewport_rect: 0x8,
        viewport_posture: 0x18,
    });
    modulesystem::editor::picking::install();
    modulesystem::editor::reset::RESET.give(splatoon3::game::sequence_interrupt::debug_reset);
    // A scene's files for a stage saved under a new name: its parameter file in the scene pack (whose StartupMap names the
    // map file), and the RSDB tables that have a row per scene (a versus stage's id and place in the list are numbered).
    modulesystem::editor::new_stage::AT.give(modulesystem::editor::new_stage::At {
        scene_param: ("Scene/", ".engine__scene__SceneParam.bgyml"),
        startup_map: &["Components", "StartupMap"],
        tables: &[
            modulesystem::editor::new_stage::Table { path: "RSDB/SceneInfo.Product.100.rstbl.byml", numbered: &[] },
            modulesystem::editor::new_stage::Table {
                path: "RSDB/VersusSceneInfo.Product.100.rstbl.byml",
                numbered: &["Id", "DisplayOrder"],
            },
        ],
        tags: Some("RSDB/Tag.Product.100.rstbl.byml"),
    });
    modulesystem::editor::debug_draw::install();
    modulesystem::editor::install(modulesystem::editor::Addrs { known_as: |_| None });
    modulesystem::editor::ui::register();
}
