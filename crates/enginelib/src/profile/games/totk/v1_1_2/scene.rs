// The scene's drawing of actors, and the HUD. Where TotK 1.1.2 keeps them.

use crate::profile::engines::modulesystem;

pub(super) fn give() {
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

