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
    {
        use crate::profile::engines::modulesystem::editor::systems::{Field, Kind, Object, Part, Settings, Table, SETTINGS};
        SETTINGS.give(&[
            // Chemistry: main+0x10ad000 copies Chemical/WorldParam into the chemistry world (TotK 1.1.2).
            Settings {
                class: 0x42e00b8,
                object: Object::Module(&[0x40]),
                fields: &[
                    Field { name: 0x376ce8d, at: 0x1e0, kind: Kind::F32, set: None },
                    Field { name: 0x3744b76, at: 0x1e4, kind: Kind::F32, set: None },
                    Field { name: 0x3764fdc, at: 0x1e8, kind: Kind::F32, set: None },
                    Field { name: 0x378dfbb, at: 0x1ec, kind: Kind::F32, set: None },
                    Field { name: 0x378dfce, at: 0x1f0, kind: Kind::F32, set: None },
                    Field { name: 0x3723bf3, at: 0x1f4, kind: Kind::F32, set: None },
                    Field { name: 0x36f13dc, at: 0x1f8, kind: Kind::F32, set: None },
                    Field { name: 0x3712b23, at: 0x1fc, kind: Kind::F32, set: None },
                    Field { name: 0x36d8dfc, at: 0x200, kind: Kind::F32, set: None },
                    Field { name: 0x37551e1, at: 0x204, kind: Kind::F32, set: None },
                ],
                parts: &[],
                tables: &[],
            },
            // Special powers (TotK 1.1.2, class main+0x434b208): Game/SpecialPower/SpecialPowerModuleParam, the parsed struct itself, which the
            // game reads at each use (main+0xac5fc4 and others call the field accessors, e.g. main+0xac90c4): the static at main+0x46aa7d0
            // -> +0x5118 (resource handle) -> +0x150. Value offsets and own-value flag bytes are from its field visitor main+0x12e1620.
            Settings {
                class: 0x434b208,
                object: Object::Static { global: 0x46aa7d0, steps: &[0x5118, 0x150] },
                fields: &[
                        Field { name: 0x379f9b6, at: 0xfc, kind: Kind::F32, set: Some(0x104) },
                        Field { name: 0x376e08d, at: 0xbc, kind: Kind::F32, set: Some(0x10b) },
                        Field { name: 0x379f9e1, at: 0xb0, kind: Kind::F32, set: Some(0x111) },
                        Field { name: 0x37a8552, at: 0xf0, kind: Kind::F32, set: Some(0x114) },
                        Field { name: 0x374de71, at: 0xe4, kind: Kind::F32, set: Some(0x118) },
                        Field { name: 0x36ea3e6, at: 0xf4, kind: Kind::F32, set: Some(0x119) },
                        Field { name: 0x37b893c, at: 0xf8, kind: Kind::F32, set: Some(0x11a) },
                        Field { name: 0x374de89, at: 0x90, kind: Kind::F32, set: Some(0x11b) },
                        Field { name: 0x374dea1, at: 0x98, kind: Kind::F32, set: Some(0x11e) },
                        Field { name: 0x37c8bd2, at: 0x8c, kind: Kind::F32, set: Some(0x11f) },
                        Field { name: 0x375635b, at: 0x34, kind: Kind::F32, set: Some(0x121) },
                        Field { name: 0x37c8bed, at: 0x60, kind: Kind::F32, set: Some(0x123) },
                        Field { name: 0x374debc, at: 0x58, kind: Kind::F32, set: Some(0x124) },
                        Field { name: 0x372cfd3, at: 0x5c, kind: Kind::F32, set: Some(0x125) },
                        Field { name: 0x375e229, at: 0x4c, kind: Kind::F32, set: Some(0x127) },
                        Field { name: 0x37c0dd8, at: 0x50, kind: Kind::F32, set: Some(0x128) },
                        Field { name: 0x36ea402, at: 0x84, kind: Kind::F32, set: Some(0x129) },
                        Field { name: 0x3776370, at: 0x64, kind: Kind::F32, set: Some(0x12a) },
                        Field { name: 0x3745fc8, at: 0x70, kind: Kind::F32, set: Some(0x12c) },
                        Field { name: 0x371c59f, at: 0x44, kind: Kind::F32, set: Some(0x12d) },
                        Field { name: 0x372cff1, at: 0x40, kind: Kind::F32, set: Some(0x12e) },
                        Field { name: 0x36e2514, at: 0x3c, kind: Kind::F32, set: Some(0x12f) },
                        Field { name: 0x37da0e5, at: 0x80, kind: Kind::F32, set: Some(0x130) },
                        Field { name: 0x37b0abf, at: 0x9c, kind: Kind::F32, set: Some(0x131) },
                        Field { name: 0x3745fe4, at: 0xa4, kind: Kind::F32, set: Some(0x133) },
                        Field { name: 0x37b0ada, at: 0x78, kind: Kind::F32, set: Some(0x134) },
                        Field { name: 0x377638f, at: 0x6c, kind: Kind::F32, set: Some(0x135) },
                        Field { name: 0x37c8c06, at: 0x74, kind: Kind::F32, set: Some(0x136) },
                        Field { name: 0x3713cbf, at: 0x68, kind: Kind::F32, set: Some(0x137) },
                        Field { name: 0x3756374, at: 0x38, kind: Kind::F32, set: Some(0x138) },
                ],
                parts: &[],
                tables: &[],
            },
            // Combining (TotK 1.1.2, class main+0x42e2910): Game/Combine/CombineModuleParam, the parsed struct: the module's handle at +0x1df0
            // (main+0xf8fc80), the struct at +0x150. The controller setup main+0x13c7da0 (from main+0x696774 and main+0xf86178) reads these
            // through the field accessors when a combined vehicle's controller is built (Air / Water / Ground / Rope fields), the glider code main+0x1e05a00
            // reads the Wing fields and main+0x140617c SnappingTime. Offsets and flag bytes: its field visitor main+0x13c192c. Fields whose accessors only
            // the visitor and the copy call (AirVclCtrlRollStrength, YUP*, WindResistanceY, LiftWeightRatio, GolemHeadLiftRate, AngularDampingYaw) are not offered.
            Settings {
                class: 0x42e2910,
                object: Object::Module(&[0x1df0, 0x150]),
                fields: &[
                    Field { name: 0x37b7784, at: 0x38, kind: Kind::F32, set: Some(0xd1) },
                    Field { name: 0x373c9b8, at: 0x48, kind: Kind::F32, set: Some(0xd2) },
                    Field { name: 0x37a722c, at: 0x4c, kind: Kind::F32, set: Some(0xd3) },
                    Field { name: 0x37753b5, at: 0x44, kind: Kind::F32, set: Some(0xd4) },
                    Field { name: 0x37d8efb, at: 0x40, kind: Kind::F32, set: Some(0xd5) },
                    Field { name: 0x37753ce, at: 0x34, kind: Kind::F32, set: Some(0xd6) },
                    Field { name: 0x371b3f7, at: 0x30, kind: Kind::F32, set: Some(0xd7) },
                    Field { name: 0x37753e9, at: 0x9c, kind: Kind::F32, set: Some(0xd8) },
                    Field { name: 0x373c9ce, at: 0x98, kind: Kind::F32, set: Some(0xd9) },
                    Field { name: 0x372c194, at: 0xa8, kind: Kind::F32, set: Some(0xda) },
                    Field { name: 0x370aa32, at: 0xac, kind: Kind::F32, set: Some(0xdb) },
                    Field { name: 0x375d089, at: 0xa4, kind: Kind::F32, set: Some(0xdc) },
                    Field { name: 0x371b412, at: 0xa0, kind: Kind::F32, set: Some(0xdd) },
                    Field { name: 0x373c9e8, at: 0x94, kind: Kind::F32, set: Some(0xde) },
                    Field { name: 0x3723cb8, at: 0x90, kind: Kind::F32, set: Some(0xdf) },
                    Field { name: 0x374cbf5, at: 0x64, kind: Kind::F32, set: Some(0xe0) },
                    Field { name: 0x373ca05, at: 0x60, kind: Kind::F32, set: Some(0xe1) },
                    Field { name: 0x37650d0, at: 0x70, kind: Kind::F32, set: Some(0xe2) },
                    Field { name: 0x379635a, at: 0x74, kind: Kind::F32, set: Some(0xe3) },
                    Field { name: 0x376cf7f, at: 0x6c, kind: Kind::F32, set: Some(0xe4) },
                    Field { name: 0x379e91f, at: 0x68, kind: Kind::F32, set: Some(0xe5) },
                    Field { name: 0x3723cd5, at: 0x5c, kind: Kind::F32, set: Some(0xe6) },
                    Field { name: 0x37a7243, at: 0x58, kind: Kind::F32, set: Some(0xe7) },
                    Field { name: 0x373ca20, at: 0x80, kind: Kind::F32, set: Some(0xe8) },
                    Field { name: 0x37d04ef, at: 0x7c, kind: Kind::F32, set: Some(0xe9) },
                    Field { name: 0x37552c6, at: 0x84, kind: Kind::F32, set: Some(0xea) },
                    Field { name: 0x36f149c, at: 0x88, kind: Kind::F32, set: Some(0xeb) },
                    Field { name: 0x37b779c, at: 0xbc, kind: Kind::F32, set: Some(0xec) },
                    Field { name: 0x370aa4b, at: 0xb8, kind: Kind::F32, set: Some(0xed) },
                    Field { name: 0x37d8f14, at: 0xb4, kind: Kind::F32, set: Some(0xee) },
                    Field { name: 0x36f14b8, at: 0xc0, kind: Kind::F32, set: Some(0xef) },
                    Field { name: 0x377d576, at: 0xc4, kind: Kind::F32, set: Some(0xf0) },
                    Field { name: 0x376cf9b, at: 0x8c, kind: Kind::S32, set: Some(0xf7) },
                ],
                parts: &[],
                tables: &[],
            },
            // Game balance (TotK 1.1.2, class main+0x4353a58): the parsed battle parameter struct, the static main+0x46abf50 -> +0x150
            // (main+0xbc443c); main+0xbc1474 reads FramesConsiderNotAttackedRecent through main+0xbc46d0 at each call. Offsets and flag
            // byte from its field visitor main+0x17a0490.
            Settings {
                class: 0x4353a58,
                object: Object::Static { global: 0x46abf50, steps: &[0x150] },
                fields: &[Field { name: 0x377e581, at: 0x58, kind: Kind::F32, set: Some(0x6b) }],
                parts: &[],
                tables: &[],
            },
            // Game effects (TotK 1.1.2, class main+0x42e47f0): System/GameEffect/EffectModuleParam/Default, the parsed struct at
            // [[static main+0x4696cd8]+0x9de8]+0x150, which the cloud colouring main+0xb8d8f4 reads each time it runs. Offsets and flag
            // bytes from the field visitors main+0x13d479c (the struct), main+0x13d4110 (a cloud entry), main+0x13d45a8 (a weather).
            Settings {
                class: 0x42e47f0,
                object: Object::Static { global: 0x4696cd8, steps: &[0x9de8, 0x150] },
                // The areas main+0xd88ecc tests the player's position against (accessors main+0xd8a28c, 0xd8a334, 0xd8a2e0, 0x10b5624, 0xb75ba0).
                fields: &[
                    Field { name: 0x37a72de, at: 0xbc, kind: Kind::Vec3, set: Some(0xf1) },
                    Field { name: 0x370aa82, at: 0xcc, kind: Kind::F32, set: Some(0xf2) },
                    Field { name: 0x376cfc8, at: 0xc8, kind: Kind::F32, set: Some(0xf3) },
                    Field { name: 0x37d0536, at: 0x98, kind: Kind::Vec3, set: Some(0xf5) },
                    Field { name: 0x370aa9f, at: 0xa8, kind: Kind::F32, set: Some(0xf6) },
                    Field { name: 0x37b77c4, at: 0xa4, kind: Kind::F32, set: Some(0xf7) },
                    Field { name: 0x3744c3f, at: 0xe0, kind: Kind::F32, set: Some(0xfa) },
                ],
                parts: &[
                    Part {
                        title: 0x378e099,
                        at: 0x58,
                        pointer: true,
                        fields: &[
                            Field { name: 0x3734786, at: 0x40, kind: Kind::F32, set: Some(0x64) },
                            Field { name: 0x374cc5c, at: 0x30, kind: Kind::Color, set: Some(0x65) },
                            Field { name: 0x3796384, at: 0x54, kind: Kind::Color, set: Some(0x66) },
                            Field { name: 0x3796390, at: 0x44, kind: Kind::Color, set: Some(0x67) },
                        ],
                    },
                    Part {
                        title: 0x3712bd4,
                        at: 0x90,
                        pointer: true,
                        fields: &[
                            Field { name: 0x3734786, at: 0x40, kind: Kind::F32, set: Some(0x6c) },
                            Field { name: 0x371b451, at: 0x30, kind: Kind::Color, set: Some(0x6d) },
                            Field { name: 0x3785a2e, at: 0x5c, kind: Kind::Color, set: Some(0x6e) },
                            Field { name: 0x37650ed, at: 0x48, kind: Kind::Color, set: Some(0x6f) },
                            Field { name: 0x37a72b1, at: 0x58, kind: Kind::F32, set: Some(0x70) },
                            Field { name: 0x36e1245, at: 0x44, kind: Kind::F32, set: Some(0x71) },
                        ],
                    },
                    Part {
                        title: 0x37a72c2,
                        at: 0x88,
                        pointer: true,
                        fields: &[
                            Field { name: 0x3734786, at: 0x40, kind: Kind::F32, set: Some(0x6c) },
                            Field { name: 0x371b451, at: 0x30, kind: Kind::Color, set: Some(0x6d) },
                            Field { name: 0x3785a2e, at: 0x5c, kind: Kind::Color, set: Some(0x6e) },
                            Field { name: 0x37650ed, at: 0x48, kind: Kind::Color, set: Some(0x6f) },
                            Field { name: 0x37a72b1, at: 0x58, kind: Kind::F32, set: Some(0x70) },
                            Field { name: 0x36e1245, at: 0x44, kind: Kind::F32, set: Some(0x71) },
                        ],
                    },
                ],
                tables: &[
                    Table {
                        title: Some(0x377542f),
                        at: 0x60,
                        count: 8,
                        array: 0x10,
                        stride: 8,
                        indirect: true,
                        label: None,
                        row: "Hour",
                        fields: &[
                            Field { name: 0x3734786, at: 0x40, kind: Kind::F32, set: Some(0x64) },
                            Field { name: 0x374cc5c, at: 0x30, kind: Kind::Color, set: Some(0x65) },
                            Field { name: 0x3796384, at: 0x54, kind: Kind::Color, set: Some(0x66) },
                            Field { name: 0x3796390, at: 0x44, kind: Kind::Color, set: Some(0x67) },
                        ],
                        live: &[],
                    },
                    Table {
                        title: Some(0x379639d),
                        at: 0x30,
                        count: 0x24,
                        array: 0x18,
                        stride: 16,
                        indirect: false,
                        label: None,
                        row: "Hour",
                        fields: &[Field { name: 0x379639d, at: 0, kind: Kind::Color, set: None }],
                        live: &[],
                    },
                ],
            },
            // Game balance, battle tension (TotK 1.1.2, class main+0x4353a58): GameBalance/BattleInfoMgrParam/BattleInfoMgrParam_Default, the parsed
            // struct at [[[static main+0x46abf48]+0x4500]+0x150] (main+0x158e39c reaches the manager at module+0x4500; its first word is the file's handle,
            // set by main+0x115be3c). Read each time by main+0xbc30a0 (tension coefficients, enemy distance) through the accessors of the visitor
            // main+0x179f33c. LifeGaugeLimitDistance has no reader besides the visitor and the copy, and the four *Dist fields main+0x158e240 reads
            // are not at this struct's offsets, so they are not offered.
            Settings {
                class: 0x4353a58,
                object: Object::Static { global: 0x46abf48, steps: &[0x4500, 0x150] },
                fields: &[
                    Field { name: 0x376e20a, at: 0x6c, kind: Kind::F32, set: Some(0x78) },
                    Field { name: 0x378f429, at: 0x74, kind: Kind::F32, set: Some(0x79) },
                    Field { name: 0x377e56d, at: 0x68, kind: Kind::F32, set: Some(0x7a) },
                ],
                parts: &[],
                tables: &[],
            },
            // Effect (TotK 1.1.2, class main+0x4600ec0): the limiter groups of Effect/Setting/EffectLimiterGroupList, which main+0xe07040
            // puts into the effect system ([module+0xd8], list at +0x64ea8: count, array of 0x70-byte records, name pointer first).
            // main+0xd0bd74 tests +0x38 < +0x34 (EmitLimit), main+0x228fff8 +0x38 < +0x30 (FadeLimit), when an effect is emitted.
            Settings {
                class: 0x4600ec0,
                object: Object::Module(&[0xd8]),
                fields: &[],
                parts: &[],
                tables: &[Table {
                    title: None,
                    at: 0x64ea8,
                    count: 0,
                    array: 8,
                    stride: 0x70,
                    indirect: false,
                    label: Some(0),
                    row: "Group",
                    fields: &[
                        Field { name: 0x3752b39, at: 0x34, kind: Kind::S32, set: None },
                        Field { name: 0x372187e, at: 0x30, kind: Kind::S32, set: None },
                    ],
                    live: &[("Running now", 0x38)],
                }],
            },
        ]);
    }
    modulesystem::editor::debug_draw::install();
    #[cfg(nx_native)]
    modulesystem::editor::depths_light::LIGHT.give(modulesystem::editor::depths_light::DepthsLight {
        shown: model::lit_areas_shown,
        set: model::show_lit_areas,
    });
    totk::npc_names::install(totk::npc_names::At { name_of: 0xcfe800 });
    modulesystem::editor::reset::RESET.give(modulesystem::gmd::game_data_mgr::reset_gimmick);
    modulesystem::editor::picking::install();
    modulesystem::editor::install(
        modulesystem::editor::Addrs { known_as: totk::npc_names::known_as },
    );
    #[cfg(any(target_os = "macos", target_os = "ios", windows))]
    modulesystem::editor::ui::register();
}
