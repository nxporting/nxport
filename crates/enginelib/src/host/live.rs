// Settings that change while the game runs: each starts from the resolved settings, the window's menu changes it, and
// the change is kept in the game's own settings file (config::remember), a layer above the app's, so the next run
// starts with it. The engine reads these here, not settings::get(), wherever it reads them per frame or per sample.
// The switches are the desktop menus' (host/menu/mod.rs); iOS sets some at launch.
#![cfg_attr(target_os = "ios", allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::LazyLock;

use crate::settings::{get, SettingsPatch};

struct Live {
    frame_limit: AtomicU32,
    volume: AtomicU32,
    muted: AtomicBool,
    rumble: AtomicBool,
    /// Rumble strength in percent.
    rumble_scale: AtomicU32,
    touch: AtomicBool,
    swap_ab: AtomicBool,
    swap_xy: AtomicBool,
    real_time_speed: AtomicBool,
    dynamic_aspect: AtomicBool,
    mouse_look: AtomicBool,
    stick_tilt: AtomicBool,
    exact_mouse_aim: AtomicBool,
    fps_in_title: AtomicBool,
    /// settings unity.*: texture size (i32 bits), frame rate, LOD bias.
    unity_texture_size: AtomicU32,
    unity_frame_rate: AtomicU32,
    unity_lod_bias: AtomicU32,
    /// settings::PresentMode as its index.
    present_mode: AtomicU32,
}

static LIVE: LazyLock<Live> = LazyLock::new(|| {
    let s = get();
    Live {
        frame_limit: AtomicU32::new(s.display.frame_limit.clamp(30, 144)),
        volume: AtomicU32::new(s.audio.volume.min(100)),
        muted: AtomicBool::new(!s.audio.audio),
        rumble: AtomicBool::new(!s.input.no_rumble),
        rumble_scale: AtomicU32::new((s.input.rumble_scale * 100.0).round().clamp(0.0, 400.0) as u32),
        touch: AtomicBool::new(!s.input.no_touch),
        swap_ab: AtomicBool::new(s.input.swap_ab),
        swap_xy: AtomicBool::new(s.input.swap_xy),
        real_time_speed: AtomicBool::new(s.totk.enhancements.dynamic_fps),
        dynamic_aspect: AtomicBool::new(s.totk.enhancements.dynamic_aspect_ratio),
        mouse_look: AtomicBool::new(s.input.mouse_look),
        stick_tilt: AtomicBool::new(s.input.stick_tilt),
        exact_mouse_aim: AtomicBool::new(s.totk.enhancements.exact_mouse_aim),
        fps_in_title: AtomicBool::new(s.display.fps_in_title),
        unity_texture_size: AtomicU32::new(s.unity.unity_texture_size.clamp(-1, 3) as u32),
        unity_frame_rate: AtomicU32::new(s.unity.unity_frame_rate),
        unity_lod_bias: AtomicU32::new(s.unity.unity_lod_bias.clamp(25, 400)),
        present_mode: AtomicU32::new(s.display.present_mode as u32),
    }
});

/// The display's refresh rate in Hz (f32 bits; 0: unknown), which the window keeps current: with vsync the display
/// paces at it.
static REFRESH: AtomicU32 = AtomicU32::new(0);

/// The refresh rate in whole Hz (0: unknown).
pub fn refresh_rate() -> u32 {
    refresh_hz().round() as u32
}

/// The refresh rate as the display reports it (59.94 Hz, 143.86 Hz).
pub fn refresh_hz() -> f32 {
    f32::from_bits(REFRESH.load(Relaxed))
}

pub fn set_refresh_rate(hz: f32) {
    REFRESH.store(hz.to_bits(), Relaxed);
}

/// The frame-rate limit when the title may run faster than 30 fps (the 30 fps setting is overlay::fps_mode's).
pub fn frame_limit() -> u32 {
    LIVE.frame_limit.load(Relaxed)
}

pub fn set_frame_limit(fps: u32) {
    LIVE.frame_limit.store(fps, Relaxed);
    crate::config::remember(|p| p.display.frame_limit = Some(fps));
}

/// How frames reach the screen as chosen in the menu (Display > Presentation).
pub fn chosen_present_mode() -> crate::settings::PresentMode {
    use crate::settings::PresentMode::*;
    [Standard, Adaptive, DisplayLink][LIVE.present_mode.load(Relaxed).min(2) as usize]
}

/// The presentation mode in effect: adaptive presents as standard in a window, where macOS composites at the fixed
/// refresh and variable refresh is not available (a windowed adaptive session: every frame 8.3 or 16.7 ms apart).
/// Display-synced presents as standard where there is no display link.
pub fn present_mode() -> crate::settings::PresentMode {
    in_effect(chosen_present_mode(), FULL_SCREEN.load(Relaxed), cfg!(target_vendor = "apple"))
}

/// `chosen` as the host can present it: display-synced presentation is the display link's (Apple hosts), and
/// adaptive needs full screen; either else is standard.
fn in_effect(chosen: crate::settings::PresentMode, full_screen: bool, display_link: bool) -> crate::settings::PresentMode {
    use crate::settings::PresentMode::*;
    match chosen {
        Adaptive if !full_screen => Standard,
        DisplayLink if !display_link => Standard,
        m => m,
    }
}

#[cfg(test)]
mod present_mode_tests {
    use super::in_effect;
    use crate::settings::PresentMode::*;

    #[test]
    fn modes_a_host_cannot_present_are_standard() {
        assert_eq!(in_effect(Adaptive, false, false), Standard);
        assert_eq!(in_effect(Adaptive, true, false), Adaptive);
        assert_eq!(in_effect(DisplayLink, true, false), Standard);
        assert_eq!(in_effect(DisplayLink, false, true), DisplayLink);
        assert_eq!(in_effect(Standard, true, true), Standard);
    }
}

static FULL_SCREEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The game window is full screen (updated by the window's host twice a second).
pub fn set_full_screen(on: bool) {
    FULL_SCREEN.store(on, Relaxed);
}

pub fn set_present_mode(m: crate::settings::PresentMode) {
    LIVE.present_mode.store(m as u32, Relaxed);
    crate::config::remember(|p| p.display.present_mode = Some(m));
}

/// The output gain: 0 when muted.
pub fn gain() -> f32 {
    if LIVE.muted.load(Relaxed) {
        0.0
    } else {
        LIVE.volume.load(Relaxed) as f32 / 100.0
    }
}

pub fn volume() -> u32 {
    LIVE.volume.load(Relaxed)
}

pub fn set_volume(percent: u32) {
    LIVE.volume.store(percent, Relaxed);
    crate::config::remember(|p| p.audio.volume = Some(percent));
}

pub fn muted() -> bool {
    LIVE.muted.load(Relaxed)
}

pub fn set_muted(on: bool) {
    LIVE.muted.store(on, Relaxed);
    crate::config::remember(|p| p.audio.audio = Some(!on));
}

pub fn rumble() -> bool {
    LIVE.rumble.load(Relaxed)
}

pub fn set_rumble(on: bool) {
    LIVE.rumble.store(on, Relaxed);
    crate::config::remember(|p| p.input.no_rumble = Some(!on));
}

/// Rumble strength as a factor.
pub fn rumble_scale() -> f32 {
    LIVE.rumble_scale.load(Relaxed) as f32 / 100.0
}

pub fn rumble_percent() -> u32 {
    LIVE.rumble_scale.load(Relaxed)
}

pub fn set_rumble_percent(percent: u32) {
    LIVE.rumble_scale.store(percent, Relaxed);
    crate::config::remember(|p| p.input.rumble_scale = Some(percent as f32 / 100.0));
}

pub fn touch() -> bool {
    LIVE.touch.load(Relaxed)
}

pub fn set_touch(on: bool) {
    LIVE.touch.store(on, Relaxed);
    crate::config::remember(|p| p.input.no_touch = Some(!on));
}

/// Physical controllers' A/B and X/Y by position, as on a Switch controller (host/input/controllers.rs applies them).
pub fn swaps() -> (bool, bool) {
    (LIVE.swap_ab.load(Relaxed), LIVE.swap_xy.load(Relaxed))
}

pub fn set_swaps(ab: bool, xy: bool) {
    LIVE.swap_ab.store(ab, Relaxed);
    LIVE.swap_xy.store(xy, Relaxed);
    crate::host::input::set_controller_swaps(ab, xy);
    crate::config::remember(|p: &mut SettingsPatch| {
        p.input.swap_ab = Some(ab);
        p.input.swap_xy = Some(xy);
    });
}

/// The window's title shows the frame rate.
pub fn fps_in_title() -> bool {
    LIVE.fps_in_title.load(Relaxed)
}

pub fn set_fps_in_title(on: bool) {
    LIVE.fps_in_title.store(on, Relaxed);
    crate::config::remember(|p| p.display.fps_in_title = Some(on));
}

/// TotK: game time from real time (profile/games/totk/frame_time.rs); off, the stock step from the present interval.
pub fn real_time_speed() -> bool {
    LIVE.real_time_speed.load(Relaxed)
}

/// Mouse look (input.mouse_look): the mouse, held by the window, moves the camera.
pub fn mouse_look() -> bool {
    LIVE.mouse_look.load(Relaxed)
}

pub fn set_mouse_look(on: bool) {
    LIVE.mouse_look.store(on, Relaxed);
    crate::config::remember(|p| p.input.mouse_look = Some(on));
}

/// Stick tilt (input.stick_tilt): the right stick's up and down also tilt the controller.
pub fn stick_tilt() -> bool {
    LIVE.stick_tilt.load(Relaxed)
}

pub fn set_stick_tilt(on: bool) {
    LIVE.stick_tilt.store(on, Relaxed);
    crate::config::remember(|p| p.input.stick_tilt = Some(on));
}

/// TotK (totk.enhancements.exact_mouse_aim): mouse look turns the camera by exact angles, not the stick.
pub fn exact_mouse_aim() -> bool {
    LIVE.exact_mouse_aim.load(Relaxed)
}

pub fn set_exact_mouse_aim(on: bool) {
    LIVE.exact_mouse_aim.store(on, Relaxed);
    crate::config::remember(|p| p.totk.enhancements.exact_mouse_aim = Some(on));
}

pub fn set_real_time_speed(on: bool) {
    LIVE.real_time_speed.store(on, Relaxed);
    crate::config::remember(|p| p.totk.enhancements.dynamic_fps = Some(on));
}

/// Unity games' settings as the menu has them now (settings unity.*).
pub struct UnityLive {
    pub texture_size: i32,
    pub frame_rate: u32,
    pub lod_bias_percent: u32,
}

pub fn unity() -> UnityLive {
    UnityLive {
        texture_size: LIVE.unity_texture_size.load(Relaxed) as i32,
        frame_rate: LIVE.unity_frame_rate.load(Relaxed),
        lod_bias_percent: LIVE.unity_lod_bias.load(Relaxed),
    }
}

pub fn set_unity_texture_size(size: i32) {
    let size = size.clamp(-1, 3);
    LIVE.unity_texture_size.store(size as u32, Relaxed);
    crate::config::remember(|p| p.unity.unity_texture_size = Some(size));
}

pub fn set_unity_frame_rate(fps: u32) {
    LIVE.unity_frame_rate.store(fps, Relaxed);
    crate::config::remember(|p| p.unity.unity_frame_rate = Some(fps));
}

pub fn set_unity_lod_bias(percent: u32) {
    let percent = percent.clamp(25, 400);
    LIVE.unity_lod_bias.store(percent, Relaxed);
    crate::config::remember(|p| p.unity.unity_lod_bias = Some(percent));
}

/// The game renders at the window's shape and follows it (a profile that can, e.g. profile/games/totk/aspect.rs); off,
/// its own 16:9 picture, letterboxed.
pub fn dynamic_aspect() -> bool {
    LIVE.dynamic_aspect.load(Relaxed)
}

pub fn set_dynamic_aspect(on: bool) {
    apply_dynamic_aspect(on);
    crate::config::remember(|p| p.totk.enhancements.dynamic_aspect_ratio = Some(on));
}

/// On, the screen's shape is reported at the next present (screen_shape); off, the game goes back to 16:9 at once.
fn apply_dynamic_aspect(on: bool) {
    if LIVE.dynamic_aspect.swap(on, Relaxed) != on {
        SHAPE_REPORTED.store(0, Relaxed);
        if !on {
            crate::profile::screen_aspect_changed(16.0 / 9.0);
        }
    }
}

/// The shape last passed on to the game (f64 bits; 0: none since the dynamic aspect ratio was switched on).
static SHAPE_REPORTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The screen's shape (width / height of what the game is shown in), from every host as it presents or lays out: the
/// macOS window (host/display/mac.rs), the Vulkan window (vulkan/window.rs) and the iOS view (host/display/ios.rs). With
/// the dynamic aspect ratio on, a game that renders at the screen's shape follows it. Whether it was passed on.
pub fn screen_shape(aspect: f64) -> bool {
    // One thread at a time: the present and the workspace's layout both report it.
    static REPORT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = REPORT.lock().unwrap();
    if !dynamic_aspect() || !aspect.is_finite() || aspect <= 0.0 {
        return false;
    }
    let prev = f64::from_bits(SHAPE_REPORTED.load(Relaxed));
    if (aspect - prev).abs() < 0.002 * aspect {
        return false;
    }
    SHAPE_REPORTED.store(aspect.to_bits(), Relaxed);
    crate::profile::screen_aspect_changed(aspect);
    true
}