// The scene's systems, its drawing of actors, and the HUD. Where TotK 1.1.2 keeps them.

use crate::profile::engines::modulesystem;

pub(super) fn give() {
    // The systems main+0x462add8's object owns (+0x1e8, by the getter main+0xcec860, which checks the thread; TotK 1.1.2).
    modulesystem::scene::system_registry::AT.give(modulesystem::scene::system_registry::At {
        owner: 0x462add8,
        registry_of: 0xcec860,
        count: 0x50,
        systems: 0x58,
    });
    // The game's list of the systems' names (its enum at main+0x438ec20, "DragonMgr, PlayingInfoMgr, ...") starts at number 2.
    modulesystem::scene::banc_load_mgr::AT.give(modulesystem::scene::banc_load_mgr::At {
        // Its getter main+0x703b98; main+0xab32b8 maps places to areas "%c-%c" with the grid.
        number: 6,
        grid: 0xed00,
    });
    modulesystem::scene::static_compound_body_mgr::AT.give(modulesystem::scene::static_compound_body_mgr::At {
        // Its getter main+0x11af654.
        number: 9,
        field_corner: [-5000.0, -4000.0],
        field_sections: [10, 8],
        section_size: 1000.0,
        field_name: 0x940,
        load_kind: 0x93c,
        around_loaded: 0xb60,
        // main+0x99b634 walks 16 in each of two banks, 0x48 bytes apiece: the handle on the file's resource at +0x8 (its
        // unit at +0x10), the set at +0x30; the unit's path string (main+0x77e3c8 names the file by it) at +0x2d8.
        record_banks: &[0x30, 0x4b0],
        records_per_bank: 16,
        record_size: 0x48,
        record_set: 0x30,
        record_resource: 0x10,
        resource_path: 0x2d8,
    });
    modulesystem::scene::warp_mgr::AT.give(modulesystem::scene::warp_mgr::At {
        // Its getter main+0x12026c0; main+0x198ed5c is what the map screen (main+0x1afe0b0) calls to go to a place.
        number: 0x20,
        warp: 0x198ed5c,
    });
    modulesystem::engine::ui::hud_switch::install(modulesystem::engine::ui::hud_switch::At {
        count: 0x8,
        array: 0x10,
        finder: 0x28,
        method_find: 0x48,
        visible: 0x170,
        screens: 0x462cb20,
        hash: 0x688b3c,
        names: HUD_SCREENS,
    });
    // ActorRenderingProxy: static main+0x46bcfb0; groups (one per actor name) at +0x2a8, their count s32 at +0x2a0;
    // a group's records at +0x38 (pointers), their count s32 at +0x30; a record's PreActor at +0x38 and model at +0x40. The
    // game walks them so in the AI nodes of main+0x157e68c (found by PreActor = actor+0x370).
    {
        use crate::profile::games::totk::scene::actor_rendering_proxy::{self, ActorRenderingProxy};
        actor_rendering_proxy::AT.give(actor_rendering_proxy::At {
            instance: 0x46bcfb0,
            group_count: 0x2a0,
            groups: 0x2a8,
            group_records_count: 0x30,
            group_records: 0x38,
            record_pre_actor: 0x38,
            record_model: 0x40,
        });
        modulesystem::editor::picking::PROXIES
            .give(|| ActorRenderingProxy::instance().map_or_else(Vec::new, |p| p.drawn()));
    }
}

/// The HUD's screens, as the game's scripts name them (Sequence/SetVisibleHUD, CloseHUD).
const HUD_SCREENS: &[&std::ffi::CStr] = &[
    c"AppMap_00",
    c"AttentionBalloon_00",
    c"AttentionLockOn_00",
    c"BalloonMessage_00",
    c"BossLife_00",
    c"CameraPointer_00",
    c"Challenge_00",
    c"CtrlGuide_00",
    c"DoCommand_00",
    c"EnemyInfo_00",
    c"GetWindow_00",
    c"HorseGauge_00",
    c"InstantTips_00",
    c"InstantTipsWithPict_00",
    c"Location_00",
    c"NumDisplay_00",
    c"NumDisplaySecond_00",
    c"PickUp_00",
    c"PlacementShopInfo_00",
    c"Pointer_00",
    c"ReverseRecorderGauge_00",
    c"SimpleInfo_00",
    c"PlayerStatus_00",
    c"PlayerStatus3D_00",
    c"EnvironmentInfo_00",
    c"ActionGuide_00",
    c"AttachTargetSelectCommand_00",
    c"Timer_00",
];

