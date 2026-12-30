// The switches the window's menus set, where guest code is lifted.

pub use crate::host::overlay::perf_stats::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::LazyLock;

use crate::settings::FpsMode;

// The settings' values until the window's menu changes them (host/display/sdl.rs).
static UNLOCKED: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(crate::settings::get().system.fps == FpsMode::Unlocked));
static VSYNC: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(!crate::settings::get().display.no_vsync));
static ASYNC_SHADERS: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(crate::settings::get().graphics.async_pipelines));

pub fn fps_mode() -> FpsMode {
    if UNLOCKED.load(Relaxed) {
        FpsMode::Unlocked
    } else {
        FpsMode::Stock30
    }
}

pub fn set_fps_mode(mode: FpsMode) {
    UNLOCKED.store(mode == FpsMode::Unlocked, Relaxed);
}

pub fn toggle_fps_mode() -> FpsMode {
    UNLOCKED.fetch_not(Relaxed);
    fps_mode()
}

pub fn is_vsync() -> bool {
    VSYNC.load(Relaxed)
}

pub fn set_vsync(on: bool) {
    VSYNC.store(on, Relaxed);
}

/// Frames reach the screen only at its refreshes (host/overlay/metal.rs): here only with vsync (vsync off presents at once).
pub fn paces_to_refresh() -> bool {
    is_vsync()
}

pub fn toggle_vsync() -> bool {
    !VSYNC.fetch_not(Relaxed)
}

static LOW_LATENCY: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(crate::settings::get().display.low_latency));

/// Whether at most one finished frame may wait for the screen (settings display.low_latency; Vulkan window.rs).
pub fn is_low_latency() -> bool {
    LOW_LATENCY.load(Relaxed)
}

pub fn toggle_low_latency() -> bool {
    !LOW_LATENCY.fetch_not(Relaxed)
}

pub fn is_async_shaders() -> bool {
    ASYNC_SHADERS.load(Relaxed)
}

pub fn set_async_shaders(on: bool) {
    ASYNC_SHADERS.store(on, Relaxed);
}

pub fn toggle_async_shaders() -> bool {
    !ASYNC_SHADERS.fetch_not(Relaxed)
}
