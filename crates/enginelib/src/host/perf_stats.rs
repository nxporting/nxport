// The performance overlay's numbers and window, shared by its renderers: Metal in host/overlay/metal.rs, Vulkan in vulkan/overlay.rs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

static OVERLAY_ENABLED: AtomicBool = AtomicBool::new(false);

pub fn is_overlay_enabled() -> bool {
    OVERLAY_ENABLED.load(Ordering::Relaxed)
}

pub fn set_overlay_enabled(val: bool) {
    OVERLAY_ENABLED.store(val, Ordering::Relaxed);
}

pub fn toggle_overlay() -> bool {
    let next = !is_overlay_enabled();
    set_overlay_enabled(next);
    next
}

/// The shader-compile line (draw_shader_progress): 0 not read from the settings yet, 1 off, 2 on.
static SHADER_INDICATOR: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn is_shader_indicator() -> bool {
    match SHADER_INDICATOR.load(Ordering::Relaxed) {
        0 => crate::settings::get().display.shader_indicator,
        v => v == 2,
    }
}

pub fn set_shader_indicator(on: bool) {
    SHADER_INDICATOR.store(1 + on as u8, Ordering::Relaxed);
}

pub fn toggle_shader_indicator() -> bool {
    let next = !is_shader_indicator();
    SHADER_INDICATOR.store(1 + next as u8, Ordering::Relaxed);
    next
}

// ---------------------------------------------------------------------------
// Frame Performance Metrics
// ---------------------------------------------------------------------------

pub const HISTORY_LEN: usize = 120;

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    pub fps: f32,
    pub avg_fps: f32,
    pub p1_low_fps: f32,
    pub frame_time_ms: f32,
    pub gpu_time_ms: f32,
    pub submit_wait_ms: f32,
    pub vsync_wait_ms: f32,
    pub submits: u64,
    pub draws: u64,
    pub passes: u64,
    pub memory_mb: u64,
}

struct FrameHistory {
    times: [f32; HISTORY_LEN],
    head: usize,
    count: usize,
    last_present: Option<Instant>,
    stats: FrameStats,
}

impl FrameHistory {
    const fn new() -> Self {
        Self {
            times: [0.0; HISTORY_LEN],
            head: 0,
            count: 0,
            last_present: None,
            stats: FrameStats {
                fps: 0.0,
                avg_fps: 0.0,
                p1_low_fps: 0.0,
                frame_time_ms: 0.0,
                gpu_time_ms: 0.0,
                submit_wait_ms: 0.0,
                vsync_wait_ms: 0.0,
                submits: 0,
                draws: 0,
                passes: 0,
                memory_mb: 0,
            },
        }
    }
}

static HISTORY: Mutex<FrameHistory> = Mutex::new(FrameHistory::new());

/// Record performance metrics for the frame just presented.
pub fn record_present(
    gpu_ms: f32,
    submit_wait_ms: f32,
    vsync_wait_ms: f32,
    submits: u64,
    draws: u64,
    passes: u64,
    memory_bytes: u64,
) {
    let now = Instant::now();
    let mut h = HISTORY.lock().unwrap();
    let dt_ms = match h.last_present {
        Some(last) => now.duration_since(last).as_secs_f32() * 1000.0,
        None => 16.67,
    };
    h.last_present = Some(now);

    let idx = h.head;
    h.times[idx] = dt_ms;
    h.head = (idx + 1) % HISTORY_LEN;
    if h.count < HISTORY_LEN {
        h.count += 1;
    }

    let n = h.count;
    if n > 0 {
        let mut sum = 0.0f32;
        let mut sorted = [0.0f32; HISTORY_LEN];
        for i in 0..n {
            let t = h.times[i];
            sum += t;
            sorted[i] = t;
        }
        let avg_dt = sum / n as f32;
        let avg_fps = if avg_dt > 0.0 { 1000.0 / avg_dt } else { 0.0 };
        let inst_fps = if dt_ms > 0.0 { 1000.0 / dt_ms } else { 0.0 };

        // 1% low: 99th percentile frame duration
        let slice = &mut sorted[..n];
        slice.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p99_idx = ((n as f32 * 0.99) as usize).min(n - 1);
        let p99_dt = slice[p99_idx];
        let p1_low_fps = if p99_dt > 0.0 { 1000.0 / p99_dt } else { 0.0 };

        h.stats = FrameStats {
            fps: inst_fps,
            avg_fps,
            p1_low_fps,
            frame_time_ms: dt_ms,
            gpu_time_ms: gpu_ms,
            submit_wait_ms,
            vsync_wait_ms,
            submits,
            draws,
            passes,
            memory_mb: memory_bytes / (1024 * 1024),
        };
    }
}

// ---------------------------------------------------------------------------
// The overlay's window, on every renderer
// ---------------------------------------------------------------------------

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
use dear_imgui_rs as imgui;

/// The stats, and the frame times oldest first with how many there are.
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub fn snapshot() -> (FrameStats, [f32; HISTORY_LEN], usize) {
    let h = HISTORY.lock().unwrap();
    let mut buf = [0.0f32; HISTORY_LEN];
    let n = h.count;
    if n > 0 {
        let start = (h.head + HISTORY_LEN - n) % HISTORY_LEN;
        for i in 0..n {
            buf[i] = h.times[(start + i) % HISTORY_LEN];
        }
    }
    (h.stats, buf, n)
}

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
/// `compiling`: the frame skipped draws whose pipelines are still compiling.
pub fn draw_window(ui: &imgui::Ui, w: f32, stats: &FrameStats, times: &[f32], compiling: bool) {
    let _bg = ui.push_style_color(imgui::StyleColor::WindowBg, [0.05, 0.05, 0.08, 0.78]);
    let _border = ui.push_style_color(imgui::StyleColor::Border, [0.35, 0.35, 0.45, 0.6]);
    let _rounding = ui.push_style_var(imgui::StyleVar::WindowRounding(6.0));
    let _padding = ui.push_style_var(imgui::StyleVar::WindowPadding([10.0, 8.0]));

    // With viewports the game window is not at the desktop's origin.
    let [ox, oy] = ui.main_viewport().pos();
    unsafe {
        imgui::sys::igSetNextWindowPos(
            imgui::sys::ImVec2 { x: ox + w - 16.0, y: oy + 16.0 },
            imgui::Condition::Always as i32,
            imgui::sys::ImVec2 { x: 1.0, y: 0.0 },
        );
        // The widest it has been: the window keeps that width instead of following each frame's numbers.
        imgui::sys::igSetNextWindowSizeConstraints(
            imgui::sys::ImVec2 { x: f32::from_bits(WIDEST.load(std::sync::atomic::Ordering::Relaxed)), y: 0.0 },
            imgui::sys::ImVec2 { x: f32::MAX, y: f32::MAX },
            None,
            std::ptr::null_mut(),
        );
    }

    ui.window("Performance##Overlay")
        .flags(
            imgui::WindowFlags::NO_TITLE_BAR
                | imgui::WindowFlags::NO_RESIZE
                | imgui::WindowFlags::NO_MOVE
                | imgui::WindowFlags::NO_SCROLLBAR
                | imgui::WindowFlags::ALWAYS_AUTO_RESIZE
                | imgui::WindowFlags::NO_SAVED_SETTINGS
                | imgui::WindowFlags::NO_FOCUS_ON_APPEARING
                | imgui::WindowFlags::NO_NAV_INPUTS
                | imgui::WindowFlags::NO_NAV_FOCUS
                | imgui::WindowFlags::NO_MOUSE_INPUTS,
        )
        .build(|| {
            // The frame rate the settings aim for (the limit in effect, 30 at the original setting): colours and the
            // graph are judged against its frame time, not against a fixed 60.
            let target = match crate::host::overlay::fps_mode() {
                crate::settings::FpsMode::Stock30 => 30.0,
                _ => crate::host::live::frame_limit().max(1) as f32,
            };
            let budget_ms = 1000.0 / target;
            let fps_color = if stats.fps >= target * 0.97 {
                [0.25, 0.95, 0.35, 1.0]
            } else if stats.fps >= target * 0.5 {
                [0.95, 0.85, 0.2, 1.0]
            } else {
                [0.95, 0.3, 0.2, 1.0]
            };
            ui.text_colored(fps_color, format!("{:.0} fps", stats.fps));
            ui.same_line();
            ui.text_disabled(format!("of {target:.0}   {:.1} ms   1% low {:.0}   average {:.0}", stats.frame_time_ms, stats.p1_low_fps, stats.avg_fps));

            // The frame times, from 0 to twice the frame budget, so the budget sits at mid-height.
            if times.len() > 1 {
                ui.plot_lines_config("##frametime", times)
                    .scale_min(0.0)
                    .scale_max(budget_ms * 2.0)
                    .graph_size([250.0, 40.0])
                    .overlay_text(format!("budget {budget_ms:.1} ms"))
                    .build();
            }

            ui.text_disabled(format!(
                "GPU {:.1} ms   waiting on the GPU {:.1} ms   waiting for the display {:.1} ms",
                stats.gpu_time_ms, stats.submit_wait_ms, stats.vsync_wait_ms
            ));
            ui.text_disabled(format!("{} draws   {} render passes   {} MB", stats.draws, stats.passes, stats.memory_mb));
            if compiling {
                ui.text_colored([0.95, 0.85, 0.2, 1.0], "Compiling shaders");
            }
            let width = ui.window_size()[0];
            if width > f32::from_bits(WIDEST.load(std::sync::atomic::Ordering::Relaxed)) {
                WIDEST.store(width.to_bits(), std::sync::atomic::Ordering::Relaxed);
            }
        });
}

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
static WIDEST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);


/// The shader compile indicator (Display > Shader Compile Indicator): one small line on a translucent box in the top-right
/// corner with how many are done, while listed pipelines compile, missing stages translate or pipelines are made at run
/// time (gpu::pipeline_list::take_frame_progress; shown for a second at least). Draws skipped for compiling pipelines are
/// also counted in the performance window.
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub fn draw_shader_progress(ui: &imgui::Ui, w: f32, h: f32, done: usize, total: usize) {
    let _bg = ui.push_style_color(imgui::StyleColor::WindowBg, [0.0, 0.0, 0.0, 0.45]);
    // Sized by the picture's height in pixels (Retina windows have twice as many as their points): 1.6x the overlay
    // font at 1080 rows.
    let s = (h / 1080.0 * 1.6).max(1.2);
    let _rounding = ui.push_style_var(imgui::StyleVar::WindowRounding(5.0 * s));
    let _padding = ui.push_style_var(imgui::StyleVar::WindowPadding([9.0 * s, 5.0 * s]));
    let _border = ui.push_style_var(imgui::StyleVar::WindowBorderSize(0.0));
    let [ox, oy] = ui.main_viewport().pos();
    unsafe {
        imgui::sys::igSetNextWindowPos(
            imgui::sys::ImVec2 { x: ox + w - 14.0 * s, y: oy + 14.0 * s },
            imgui::Condition::Always as i32,
            imgui::sys::ImVec2 { x: 1.0, y: 0.0 },
        );
    }
    ui.window("Shaders##Progress")
        .flags(
            imgui::WindowFlags::NO_TITLE_BAR
                | imgui::WindowFlags::NO_RESIZE
                | imgui::WindowFlags::NO_MOVE
                | imgui::WindowFlags::NO_SCROLLBAR
                | imgui::WindowFlags::ALWAYS_AUTO_RESIZE
                | imgui::WindowFlags::NO_SAVED_SETTINGS
                | imgui::WindowFlags::NO_FOCUS_ON_APPEARING
                | imgui::WindowFlags::NO_NAV_INPUTS
                | imgui::WindowFlags::NO_NAV_FOCUS
                | imgui::WindowFlags::NO_MOUSE_INPUTS,
        )
        .build(|| {
            ui.set_window_font_scale(s);
            ui.text_colored([1.0, 1.0, 1.0, 0.85], format!("Compiling shaders {done} / {total}"));
        });
}
