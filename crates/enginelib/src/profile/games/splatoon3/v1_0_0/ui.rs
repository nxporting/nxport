// The HUD's screens. Where Splatoon 3 1.0.0 keeps them.

use crate::profile::engines::modulesystem;

pub(super) fn give() {
    // The screen manager as TotK 1.1.2's (screen +0x170: drawn), and the HUD's screens (in-match and in-field layouts:
    // versus, Salmon Run, hero mode, the hub's; not menus, talk windows, fades or results).
    modulesystem::engine::ui::hud_switch::install(modulesystem::engine::ui::hud_switch::At {
        count: 0x8,
        array: 0x10,
        finder: 0x28,
        method_find: 0x48,
        visible: 0x170,
        screens: 0x5791080,
        hash: 0xf7694c,
        names: HUD_SCREENS,
    });
}

/// The HUD's screens (layout names).
const HUD_SCREENS: &[&std::ffi::CStr] = &[
    c"VS_MainTV_00",
    c"VS_Beat_00",
    c"VS_BeatMessage_00",
    c"VS_Beaten_00",
    c"VS_MapLine_00",
    c"VS_BeatenNotice_00",
    c"VS_Emote_00",
    c"VS_PointFlag_00",
    c"VS_PointTrap_00",
    c"VS_PointSpecial_00",
    c"VS_AnnounceAllBeat_00",
    c"VS_AnnounceVsRule_00",
    c"VS_MiiName_00",
    c"VS_Energy_00",
    c"VS_LiftCount_00",
    c"VS_ShachihokoCaution_00",
    c"VS_ShachihokoCount_00",
    c"VS_ShachihokoGoal_00",
    c"VS_ShachihokoCheckPoint_00",
    c"VS_ClamCount_00",
    c"VS_ClamCount_01",
    c"VS_ClamGoal_00",
    c"VS_AutoWatching_00",
    c"Coop_MainTV_00",
    c"Coop_Beaten_00",
    c"Coop_LastOne_00",
    c"Coop_Target_00",
    c"Coop_WaveHeight_00",
    c"Coop_WpnChange_00",
    c"Coop_PlayerName_00",
    c"Coop_MachinePosition_00",
    c"Coop_BossGauge_00",
    c"Coop_GuideBtn_00",
    c"Msn_MainTV_00",
    c"Msn_WdmMainTV_00",
    c"Msn_CheckPoint_00",
    c"Msn_RespawnCount_00",
    c"Msn_Rogaining_00",
    c"Msn_Canning_00",
    c"Msn_LvUPInfo_00",
    c"Msn_PointGuide_00",
    c"Msn_SearchMarker_00",
    c"Msn_BossMarker_00",
    c"Cmn_NoInk_00",
    c"Cmn_GuideBtn_00",
    c"Cmn_GuideActionPoint_00",
    c"Cmn_Balloon_00",
    c"Cmn_InterimAnnounce_00",
    c"Cmn_Status_00",
    c"Lobby_GuideBtn_00",
    c"Shr_Points_00",
    c"Plz_PointerGuide_00",
];
