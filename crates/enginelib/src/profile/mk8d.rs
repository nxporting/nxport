// Profile definition for Mario Kart 8 Deluxe.

use super::{GameKind, GameProfile, MK8D_TITLE_ID};
use crate::settings::profiles::Platform;

fn platform_options(platform: Platform) -> crate::settings::SettingsPatch {
    let mut s = crate::settings::SettingsPatch::default();
    // With the Vulkan early fence (one frame of overlap), moving the cursor on Select a Mii draws the "Player" label's
    // glyphs (or "ver. 4", "Create a Mii") over the title for a frame or two after each move. The same frames every
    // run; the visibility trap finds no early read of GPU results, and full frame waits remove it. Cause still open
    // (llmtalk/TODO.md); until then the fence waits for the frame there, which also takes a frame off the input delay.
    if matches!(platform, Platform::Windows) {
        s.graphics.early_fence = Some(false);
    }
    s
}

pub static PROFILE: GameProfile = GameProfile {
    kind: GameKind::MarioKart8Deluxe,
    name: "Mario Kart 8 Deluxe",
    short_name: "mk8d",
    title_id: MK8D_TITLE_ID,
    lower_left_window_origin: false,
    compute_has_preamble: true,
    versions: &[],
    shader_dirs: &[],
    options: None,
    platform_options: Some(platform_options),
    presets: &[],
    module_patches: &[],
    main_thread_tick: None,
    mods: &[],
};
