// The overlays on Metal (the performance window, drawn onto the presented frame when enabled, and the shader progress
// line), and runtime switches the menus set: the frame-rate mode (unlocked or stock 30), vsync, low latency,
// asynchronous pipeline compilation. iOS has no menu bar: its settings screen sets some of these at launch, and the rest go unused there.
#![cfg_attr(target_os = "ios", allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::settings::FpsMode;

static FPS_MODE: AtomicU8 = AtomicU8::new(1); // 0 = Stock30, 1 = Unlocked
static VSYNC: AtomicBool = AtomicBool::new(true);
static LOW_LATENCY: AtomicBool = AtomicBool::new(false);
static ASYNC_SHADERS: AtomicBool = AtomicBool::new(true);
static INITIALIZED: AtomicBool = AtomicBool::new(false);

pub use crate::host::overlay::perf_stats::*;

pub fn init() {
    if INITIALIZED.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Some(s) = crate::settings::try_get() {
        let fps_val = if s.system.fps == FpsMode::Stock30 { 0 } else { 1 };
        FPS_MODE.store(fps_val, Ordering::Relaxed);
        VSYNC.store(!s.display.no_vsync, Ordering::Relaxed);
        LOW_LATENCY.store(s.display.low_latency, Ordering::Relaxed);
        ASYNC_SHADERS.store(s.graphics.async_pipelines, Ordering::Relaxed);
    }
}

pub fn fps_mode() -> FpsMode {
    init();
    if FPS_MODE.load(Ordering::Relaxed) == 0 {
        FpsMode::Stock30
    } else {
        FpsMode::Unlocked
    }
}

pub fn set_fps_mode(mode: FpsMode) {
    init();
    FPS_MODE.store(if mode == FpsMode::Stock30 { 0 } else { 1 }, Ordering::Relaxed);
}

pub fn is_vsync() -> bool {
    init();
    VSYNC.load(Ordering::Relaxed)
}

/// Frames reach the screen only at its refreshes, so pacing works in whole refreshes: with vsync, and always on Apple
/// platforms, whose window server composites every window at the refresh (vsync off there only changes how the layer
/// hands frames over; frames timed on their own clock would land one and two refreshes apart, a stutter at a 60 limit).
pub fn paces_to_refresh() -> bool {
    is_vsync() || cfg!(target_vendor = "apple")
}

/// Whether at most one finished frame may wait for the screen (settings display.low_latency; Vulkan window.rs).
pub fn is_low_latency() -> bool {
    init();
    LOW_LATENCY.load(Ordering::Relaxed)
}

pub fn toggle_low_latency() -> bool {
    init();
    !LOW_LATENCY.fetch_xor(true, Ordering::Relaxed)
}

pub fn set_vsync(val: bool) {
    init();
    VSYNC.store(val, Ordering::Relaxed);
}

pub fn toggle_vsync() -> bool {
    let next = !is_vsync();
    set_vsync(next);
    next
}

pub fn is_async_shaders() -> bool {
    init();
    ASYNC_SHADERS.load(Ordering::Relaxed)
}

pub fn set_async_shaders(val: bool) {
    init();
    ASYNC_SHADERS.store(val, Ordering::Relaxed);
}

pub fn toggle_async_shaders() -> bool {
    let next = !is_async_shaders();
    set_async_shaders(next);
    next
}

// ---------------------------------------------------------------------------
// The overlays on Metal (macOS and iOS): the performance window and the shader progress bar, drawn with Dear ImGui
// ---------------------------------------------------------------------------

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod render_impl {
    use super::*;
    use std::cell::RefCell;
    use objc2::runtime::ProtocolObject;
    use objc2_metal::{MTLCommandBuffer, MTLDevice, MTLPixelFormat, MTLTexture};
    use dear_imgui_rs as imgui;
    use crate::host::ui::renderer::Renderer;

    struct OverlayState {
        ctx: imgui::Context,
        renderer: Renderer,
        /// The workspace's windows may leave the game window (host/workspace/viewports.rs).
        viewports: bool,
    }

    /// Whether a context made now runs with viewports: the setting, the workspace open on the thread that refreshes the
    /// window (gpu/metal/ui_present.rs: not in display-link mode), the Metal backend, and the host's windows up.
    #[cfg(target_os = "macos")]
    fn wants_viewports(workspace: bool) -> bool {
        let s = crate::settings::get();
        workspace
            && s.display.editor_viewports
            && s.graphics.gpu == crate::settings::GpuBackend::Metal
            && crate::host::live::present_mode() != crate::settings::PresentMode::DisplayLink
            && crate::host::workspace::viewports::main_surface().is_some()
    }
    #[cfg(not(target_os = "macos"))]
    fn wants_viewports(_workspace: bool) -> bool {
        false
    }

    thread_local! {
        static OVERLAY_STATE: RefCell<Option<OverlayState>> = const { RefCell::new(None) };
    }

    pub fn render(
        device: &ProtocolObject<dyn MTLDevice>,
        cb: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
    ) {
        // Taken at every present, drawn or not: the frame's skipped draws start again from zero.
        let progress = crate::gpu::pipeline_list::take_frame_progress();
        let perf = is_overlay_enabled();
        let progress = progress.filter(|p| p.is_none() || is_shader_indicator());
        let prompt = crate::host::controller_prompt::active().is_some();
        let workspace = crate::host::workspace::is_active();
        if !perf && !prompt && !matches!(progress, Some(Some(_))) && !workspace {
            return;
        }

        let (stats, buf, n) = snapshot();
        let ordered_times = (buf, n);

        // Dear ImGui takes viewports before a context's first frame only: a context another overlay made gives way to one
        // with them when the workspace opens.
        if OVERLAY_STATE.with(|st| st.borrow().as_ref().is_some_and(|s| !s.viewports)) && wants_viewports(workspace) {
            drop_thread_state();
        }
        OVERLAY_STATE.with(|st| {
            let mut lock = st.borrow_mut();
            if lock.is_none() {
                let mut ctx = imgui::Context::create();
                let viewports = wants_viewports(workspace);
                // Before the layout file is read: positions in it are screen positions with viewports.
                #[cfg(target_os = "macos")]
                if viewports {
                    crate::host::ui::viewports::use_device(device);
                    crate::host::workspace::viewports::enable(&mut ctx);
                }
                // Where the workspace's windows are: read and kept up by Dear ImGui (the file keeps its old name). A
                // run without a window leaves it alone.
                let layout = crate::config::support_dir().filter(|d| d.is_dir() && !crate::host::display::headless()).map(|d| d.join("editor_layout.ini"));
                #[cfg(target_os = "macos")]
                let layout = if viewports { layout.map(|f| crate::host::workspace::viewports::layout_file(&f)) } else { layout };
                let _ = ctx.set_ini_filename(layout);
                ctx.io_mut().set_config_macosx_behaviors(true);
                // The workspace docks its windows (host/workspace/ui.rs). Docking must be enabled before the first frame
                // and kept stable for the context's lifetime; it's inert for the non-docked overlays (perf, prompt).
                let flags = ctx.io().config_flags() | imgui::ConfigFlags::DOCKING_ENABLE;
                ctx.io_mut().set_config_flags(flags);

                // Load system font or fall back
                let font_paths = [
                    "/System/Library/Fonts/SFNS.ttf",
                    "/System/Library/Fonts/Helvetica.ttc",
                ];
                crate::host::ui::font::load(&mut ctx, &font_paths, 14.0);

                let renderer = match Renderer::new(device, &mut ctx, MTLPixelFormat::BGRA8Unorm) {
                    Ok(r) => r,
                    Err(_) => {
                        #[cfg(target_os = "macos")]
                        if viewports {
                            crate::host::workspace::viewports::shutdown(&mut ctx);
                        }
                        return;
                    }
                };
                crate::host::ui::node_canvas::register(&ctx);
                *lock = Some(OverlayState { ctx, renderer, viewports });
            }

            let Some(state) = lock.as_mut() else { return };

            // The workspace's canvas is the window in pixels (host/display/mac.rs content_size_changed): Dear ImGui lays out
            // in points and draws its fonts at the display's density. The overlays over the game's picture are drawn at
            // the picture's own resolution.
            let scale = if workspace { crate::host::display::window_scale() as f32 } else { 1.0 };
            let w = target.width() as f32 / scale;
            let h = target.height() as f32 / scale;
            let io = state.ctx.io_mut();
            io.set_display_size([w, h]);
            io.set_display_framebuffer_scale([scale, scale]);
            thread_local! {
                static LAST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
            }
            let now = std::time::Instant::now();
            let dt = LAST.with(|l| l.replace(Some(now))).map_or(1.0 / 60.0, |t| now.duration_since(t).as_secs_f32());
            io.set_delta_time(dt.max(1e-4));
            if workspace {
                crate::host::workspace::ui::apply_input(state.ctx.io_mut());
            }

            if workspace {
                crate::host::workspace::images::register(&mut state.ctx);
            }
            #[cfg(target_os = "macos")]
            if state.viewports {
                crate::host::workspace::viewports::begin_frame(&mut state.ctx);
            }
            let frame = state.ctx.begin_frame();
            {
                let ui = frame.ui();
                if perf {
                    draw_window(ui, w, &stats, &ordered_times.0[..ordered_times.1], progress == Some(None));
                }
                if let Some(Some((done, total))) = progress {
                    crate::host::overlay::perf_stats::draw_shader_progress(ui, w, h, done, total);
                }
                crate::host::controller_prompt::draw(ui, w, h);
                if workspace {
                    crate::host::workspace::ui::render(ui);
                }
            }

            let pending = frame.render(state.renderer.consumer());
            let _ = state.renderer.render(pending, cb, target, None);
            #[cfg(target_os = "macos")]
            if state.viewports {
                crate::host::workspace::viewports::end_frame(&mut state.ctx);
                crate::host::ui::viewports::draw(&state.ctx, &state.renderer, &cb.commandQueue());
            }
        });
    }

    /// Drop this thread's overlay/Dear ImGui state, so another thread may create the single allowed context: the
    /// startup-indicator thread hands the context off to the guest present thread this way (host/overlay/metal.rs, present.rs).
    pub fn drop_thread_state() {
        crate::host::ui::node_canvas::release();
        OVERLAY_STATE.with(|st| {
            #[cfg(target_os = "macos")]
            if let Some(state) = st.borrow_mut().as_mut().filter(|s| s.viewports) {
                crate::host::workspace::viewports::shutdown(&mut state.ctx);
            }
            *st.borrow_mut() = None;
        });
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use render_impl::{drop_thread_state, render};

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub fn render(
    _device: &objc2::runtime::ProtocolObject<dyn objc2_metal::MTLDevice>,
    _cb: &objc2::runtime::ProtocolObject<dyn objc2_metal::MTLCommandBuffer>,
    _target: &objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture>,
) {}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub fn drop_thread_state() {}
