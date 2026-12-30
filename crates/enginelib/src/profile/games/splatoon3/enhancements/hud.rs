// The HUD's edge elements at screen shapes other than 16:9 (Splatoon 3 1.0.0): its layouts carry no anchors (every root
// pane is centred and edge elements sit at absolute positions), so the panes that belong at the screen's sides are
// named here, from their positions in the layouts (x: +960 right edge, -960 left; y: +540 top, -540 bottom), for
// ui2d_screen_shape to move outward.

use crate::profile::libs::nn_ui2d::screen_shape::Edges;

#[rustfmt::skip]
const X: &[(&str, &str, f32)] = &[
    ("VS_MainTV_00", "N_SuperGauge_00", 960.0),
    ("VS_MainTV_00", "N_Type_00", -960.0),
    ("VS_MainTV_00", "N_All_01", 960.0),
    ("VS_MainTV_00", "L_Info_00", 960.0),
    ("Coop_MainTV_00", "N_Info_00", -960.0),
    ("Coop_MainTV_00", "N_Info_01", 960.0),
    ("Coop_MainTV_00", "N_InSignal_00", -960.0),
    ("Msn_MainTV_00", "N_WpnSet_00", 960.0),
    ("Msn_MainTV_00", "N_MsnPoint_00", 960.0),
    ("Msn_MainTV_00", "L_MsnPoint_01", 960.0),
    ("Msn_MainTV_00", "N_SuperGauge_00", 960.0),
    ("Msn_MainTV_00", "N_BuddySP_00", 960.0),
    ("Msn_MainTV_00", "L_Level_00", 960.0),
    ("Msn_MainTV_00", "N_Key_00", 960.0),
    ("Msn_MainTV_00", "N_Reset_00", 960.0),
    ("Msn_MainTV_00", "N_Pause_00", 960.0),
    ("Msn_MainTV_00", "P_WpnSetCap_00", 960.0),
    ("Msn_MainTV_00", "P_MsnPointCap_00", 960.0),
    ("Msn_MainTV_00", "P_ChangeSubCap_01", 960.0),
    ("Msn_MainTV_00", "N_ChangeSub_00", -960.0),
    ("Msn_MainTV_00", "N_TargetCount_00", -960.0),
    ("Msn_MainTV_00", "N_SubTitle_01", -960.0),
    ("Msn_MainTV_00", "P_ChangeSubCap_00", -960.0),
    ("Msn_WdmMainTV_00", "L_PartnerSP_00", 960.0),
    ("Msn_WdmMainTV_00", "L_WpnSet_00", 960.0),
    ("Msn_WdmMainTV_00", "L_Level_00", 960.0),
    ("Msn_WdmMainTV_00", "L_MsnPoint_00", 960.0),
    ("Msn_WdmMainTV_00", "L_MsnPoint_01", 960.0),
    ("Msn_WdmMainTV_00", "L_MainMenu_00", 960.0),
    ("Msn_WdmMainTV_00", "N_Reset_00", 960.0),
    ("Msn_WdmMainTV_00", "L_ChangeSub_00", -960.0),
    ("Lobby_GuideBtn_00", "L_SuperGauge_00", 960.0),
    ("Lobby_GuideBtn_00", "L_PlayerStatus_00", 960.0),
    ("Lobby_GuideBtn_00", "L_GuideBtn_00", 960.0),
    ("Lobby_GuideBtn_00", "L_GuideBtn_01", 960.0),
    ("Lobby_GuideBtn_00", "L_GuideBtn_02", 960.0),
    ("Lobby_GuideBtn_00", "N_Signal_00", -960.0),
    ("Cmn_Status_00", "N_All_00", 960.0),
    ("VS_AutoWatching_00", "N_All_00", -960.0),
    ("VS_BeatenNotice_00", "N_All_00", 960.0),
    ("Msn_Skip_00", "N_All_00", 960.0),
    ("Coop_StageName_00", "P_Logo_00", -960.0),
    ("Coop_Target_00", "N_All_00", -960.0),
];

#[rustfmt::skip]
const Y: &[(&str, &str, f32)] = &[
    ("VS_MainTV_00", "N_TerritoryGauge_00", 540.0),
    ("VS_MainTV_00", "N_Timer_00", 540.0),
    ("VS_MainTV_00", "N_SuperGauge_00", 540.0),
    ("VS_MainTV_00", "N_Type_00", -540.0),
    ("VS_MainTV_00", "N_All_01", -540.0),
    ("VS_MainTV_00", "L_Info_00", -540.0),
    ("Coop_MainTV_00", "N_Info_00", 540.0),
    ("Coop_MainTV_00", "N_Info_01", 540.0),
    ("Coop_MainTV_00", "N_InSignal_00", -540.0),
];

pub const EDGES: Edges = Edges { x: X, y: Y };
