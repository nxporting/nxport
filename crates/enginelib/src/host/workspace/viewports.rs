// The workspace's windows outside the game window (Dear ImGui viewports), the part every host shares: one `Surface` per
// viewport holding what the host's window thread and the Dear ImGui thread tell each other, the monitor list, and the
// platform callbacks Dear ImGui calls. The context lives on the thread that draws the overlay, the native windows on the
// host's window thread: the callbacks only read and write a surface and post work to the host (`Host`), whose window
// events update the surface; `begin_frame` turns those updates into Dear ImGui's PlatformRequest* flags.
//
// Positions are in the host's platform space: points, absolute on the desktop, y down.

use std::any::Any;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use dear_imgui_rs as imgui;
use imgui::sys;
use imgui::{BackendFlags, ConfigFlags, Viewport, ViewportFlags};

/// What a host does with native windows. Every call returns at once; the host runs it on its window thread.
pub trait Host: Send + Sync {
    /// Makes the window of `surface` (its state already holds the requested frame) and sets `State::created` when it is up.
    fn create(&self, surface: &Arc<Surface>, spec: &Spec);
    fn destroy(&self, id: u32);
    /// Shows the window; `focus` makes it the key window.
    fn show(&self, id: u32, focus: bool);
    /// Moves and sizes the window: its content area, platform space.
    fn set_frame(&self, id: u32, pos: [f32; 2], size: [f32; 2]);
    fn focus(&self, id: u32);
    fn set_title(&self, id: u32, title: &str);
    fn set_alpha(&self, id: u32, alpha: f32);
}

/// What Dear ImGui asked for when it made a viewport.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    /// A title bar and borders of the system; else Dear ImGui draws its own.
    pub decorated: bool,
    pub top_most: bool,
    pub no_taskbar: bool,
    pub no_focus_on_appearing: bool,
}

/// A window as the two threads see it.
#[derive(Clone, Copy, Debug)]
pub struct State {
    /// Content area, platform space.
    pub pos: [f32; 2],
    pub size: [f32; 2],
    /// Pixels per point of the screen the window is on.
    pub scale: f32,
    pub focused: bool,
    pub minimized: bool,
    /// Not visible on screen (covered or on another Space).
    pub hidden: bool,
    /// The native window exists (and its layer or surface is attached).
    pub created: bool,
    /// Set by the host when the user moved or resized the window or the host had to move it; taken by `begin_frame`.
    pub moved: bool,
    pub resized: bool,
    /// The window's close button was pressed.
    pub close: bool,
}

pub struct Surface {
    pub id: u32,
    state: Mutex<State>,
    native: OnceLock<Box<dyn Any + Send + Sync>>,
}

impl Surface {
    fn new(id: u32, pos: [f32; 2], size: [f32; 2], scale: f32) -> Arc<Self> {
        let state = State {
            pos,
            size,
            scale,
            focused: false,
            minimized: false,
            hidden: false,
            created: false,
            moved: false,
            resized: false,
            close: false,
        };
        Arc::new(Surface { id, state: Mutex::new(state), native: OnceLock::new() })
    }

    pub fn get(&self) -> State {
        *self.state.lock().unwrap()
    }

    pub fn update<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state.lock().unwrap())
    }

    /// The host's own data for this window (its layer), set once.
    pub fn set_native(&self, native: Box<dyn Any + Send + Sync>) {
        let _ = self.native.set(native);
    }

    pub fn native<T: 'static>(&self) -> Option<&T> {
        self.native.get()?.downcast_ref()
    }
}

/// A screen: its whole area and the part not covered by system bars, platform space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub work_pos: [f32; 2],
    pub work_size: [f32; 2],
}

static HOST: OnceLock<&'static dyn Host> = OnceLock::new();
static SURFACES: Mutex<Option<HashMap<u32, Arc<Surface>>>> = Mutex::new(None);
static MAIN: Mutex<Option<Arc<Surface>>> = Mutex::new(None);
static MONITORS: Mutex<(u64, Vec<Monitor>)> = Mutex::new((1, Vec::new()));
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Whether a context with viewports is alive: the game view then reports the mouse in screen coordinates.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

/// The host's window thread: the game window is up (its content area, scale) and the host handles native windows.
pub fn install_host(host: &'static dyn Host, main: [f32; 2], main_size: [f32; 2], scale: f32) -> Arc<Surface> {
    let _ = HOST.set(host);
    let s = Surface::new(0, main, main_size, scale);
    *MAIN.lock().unwrap() = Some(s.clone());
    s
}

/// The game window's surface.
pub fn main_surface() -> Option<Arc<Surface>> {
    MAIN.lock().unwrap().clone()
}

/// Where the game window's content area starts; zero without viewports.
pub fn main_origin() -> [f32; 2] {
    if !active() {
        return [0.0; 2];
    }
    main_surface().map_or([0.0; 2], |s| s.get().pos)
}

pub fn surface(id: u32) -> Option<Arc<Surface>> {
    SURFACES.lock().unwrap().as_ref()?.get(&id).cloned()
}

/// The host's screens, replaced as they change.
pub fn set_monitors(monitors: Vec<Monitor>) {
    let mut m = MONITORS.lock().unwrap();
    if m.1 != monitors {
        *m = (m.0 + 1, monitors);
    }
}

pub fn monitors() -> Vec<Monitor> {
    MONITORS.lock().unwrap().1.clone()
}

/// A window's frame that can be reached: kept when its top-left corner is inside a monitor's work area, else moved fully
/// inside the nearest monitor (a monitor that is gone, a saved position on it). Second value: whether it moved.
pub fn clamp_to_monitors(pos: [f32; 2], size: [f32; 2], monitors: &[Monitor]) -> ([f32; 2], bool) {
    let inside = |m: &Monitor, p: [f32; 2]| {
        p[0] >= m.work_pos[0] && p[1] >= m.work_pos[1] && p[0] < m.work_pos[0] + m.work_size[0] && p[1] < m.work_pos[1] + m.work_size[1]
    };
    if monitors.is_empty() || monitors.iter().any(|m| inside(m, pos)) {
        return (pos, false);
    }
    let centre = [pos[0] + size[0] / 2.0, pos[1] + size[1] / 2.0];
    let distance = |m: &Monitor| {
        let dx = (m.work_pos[0] - centre[0]).max(0.0).max(centre[0] - (m.work_pos[0] + m.work_size[0]));
        let dy = (m.work_pos[1] - centre[1]).max(0.0).max(centre[1] - (m.work_pos[1] + m.work_size[1]));
        dx * dx + dy * dy
    };
    let m = monitors.iter().min_by(|a, b| distance(a).total_cmp(&distance(b))).unwrap();
    let fit = |p: f32, extent: f32, origin: f32, room: f32| p.min(origin + room - extent).max(origin);
    let to = [fit(pos[0], size[0], m.work_pos[0], m.work_size[0]), fit(pos[1], size[1], m.work_pos[1], m.work_size[1])];
    (to, to != pos)
}

/// The ini file a viewports session uses: its own (it holds screen positions), seeded once with a copy of `plain`, the
/// file of sessions without viewports, whose positions Dear ImGui reads relative to the main viewport.
pub fn layout_file(plain: &Path) -> PathBuf {
    let own = plain.with_file_name(format!("{}_viewports.ini", plain.file_stem().and_then(|s| s.to_str()).unwrap_or("layout")));
    if !own.exists() && plain.exists() {
        let _ = std::fs::copy(plain, &own);
    }
    own
}

fn host() -> Option<&'static dyn Host> {
    HOST.get().copied()
}

fn surface_of(vp: &Viewport) -> Option<Arc<Surface>> {
    if vp.is_main() {
        main_surface()
    } else {
        surface(vp.id().raw())
    }
}

unsafe extern "C" fn create_window(vp: *mut Viewport) {
    let vp = unsafe { &mut *vp };
    let Some(host) = host() else { return };
    let flags = vp.flags();
    let id = vp.id().raw();
    let scale = main_surface().map_or(1.0, |m| m.get().scale);
    let (pos, size) = (vp.pos(), vp.size());
    let (pos, moved) = clamp_to_monitors(pos, size, &monitors());
    let s = Surface::new(id, pos, size, scale);
    s.update(|st| st.moved = moved);
    SURFACES.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, s.clone());
    let spec = Spec {
        pos,
        size,
        decorated: !flags.contains(ViewportFlags::NO_DECORATION),
        top_most: flags.contains(ViewportFlags::TOP_MOST),
        no_taskbar: flags.contains(ViewportFlags::NO_TASK_BAR_ICON),
        no_focus_on_appearing: flags.contains(ViewportFlags::NO_FOCUS_ON_APPEARING),
    };
    host.create(&s, &spec);
}

unsafe extern "C" fn destroy_window(vp: *mut Viewport) {
    let vp = unsafe { &*vp };
    if vp.is_main() {
        return;
    }
    let id = vp.id().raw();
    if let Some(m) = SURFACES.lock().unwrap().as_mut() {
        m.remove(&id);
    }
    if let Some(host) = host() {
        host.destroy(id);
    }
}

unsafe extern "C" fn show_window(vp: *mut Viewport) {
    let vp = unsafe { &*vp };
    if let Some(host) = host() {
        host.show(vp.id().raw(), !vp.flags().contains(ViewportFlags::NO_FOCUS_ON_APPEARING));
    }
}

unsafe extern "C" fn set_window_pos(vp: *mut Viewport, pos: sys::ImVec2) {
    let vp = unsafe { &*vp };
    let Some(s) = surface_of(vp) else { return };
    let size = s.update(|st| {
        st.pos = [pos.x, pos.y];
        st.size
    });
    if let Some(host) = host() {
        host.set_frame(vp.id().raw(), [pos.x, pos.y], size);
    }
}

unsafe extern "C" fn set_window_size(vp: *mut Viewport, size: sys::ImVec2) {
    let vp = unsafe { &*vp };
    let Some(s) = surface_of(vp) else { return };
    let pos = s.update(|st| {
        st.size = [size.x, size.y];
        st.pos
    });
    if let Some(host) = host() {
        host.set_frame(vp.id().raw(), pos, [size.x, size.y]);
    }
}

unsafe extern "C" fn get_window_pos(vp: *mut Viewport, out: *mut sys::ImVec2) {
    let vp = unsafe { &*vp };
    let p = surface_of(vp).map_or(vp.pos(), |s| s.get().pos);
    unsafe { *out = sys::ImVec2 { x: p[0], y: p[1] } };
}

unsafe extern "C" fn get_window_size(vp: *mut Viewport, out: *mut sys::ImVec2) {
    let vp = unsafe { &*vp };
    let p = surface_of(vp).map_or(vp.size(), |s| s.get().size);
    unsafe { *out = sys::ImVec2 { x: p[0], y: p[1] } };
}

unsafe extern "C" fn get_framebuffer_scale(vp: *mut Viewport, out: *mut sys::ImVec2) {
    let vp = unsafe { &*vp };
    let k = surface_of(vp).map_or(1.0, |s| s.get().scale);
    unsafe { *out = sys::ImVec2 { x: k, y: k } };
}

unsafe extern "C" fn set_window_focus(vp: *mut Viewport) {
    let vp = unsafe { &*vp };
    if let Some(host) = host() {
        host.focus(vp.id().raw());
    }
}

unsafe extern "C" fn get_window_focus(vp: *mut Viewport) -> bool {
    let vp = unsafe { &*vp };
    surface_of(vp).is_some_and(|s| s.get().focused)
}

unsafe extern "C" fn get_window_minimized(vp: *mut Viewport) -> bool {
    let vp = unsafe { &*vp };
    surface_of(vp).is_some_and(|s| s.get().minimized)
}

unsafe extern "C" fn set_window_title(vp: *mut Viewport, title: *const c_char) {
    let vp = unsafe { &*vp };
    if let (Some(host), false) = (host(), title.is_null()) {
        host.set_title(vp.id().raw(), &unsafe { CStr::from_ptr(title) }.to_string_lossy());
    }
}

unsafe extern "C" fn set_window_alpha(vp: *mut Viewport, alpha: f32) {
    let vp = unsafe { &*vp };
    if let Some(host) = host() {
        host.set_alpha(vp.id().raw(), alpha);
    }
}

// Marks the main viewport as the platform's window (Dear ImGui requires a handle or user data on it).
static MAIN_HANDLE: u8 = 0;

/// Turns viewports on for `ctx`, before its first frame: flags, platform callbacks, monitors, the main viewport.
/// `docking` must already be enabled.
pub fn enable(ctx: &mut imgui::Context) {
    let io = ctx.io_mut();
    let flags = io.config_flags() | ConfigFlags::VIEWPORTS_ENABLE;
    io.set_config_flags(flags);
    let backend = io.backend_flags() | BackendFlags::PLATFORM_HAS_VIEWPORTS | BackendFlags::RENDERER_HAS_VIEWPORTS;
    io.set_backend_flags(backend);
    // SAFETY: the callbacks are plain functions that do not unwind and keep no pointer to the viewport.
    unsafe {
        let pio = ctx.platform_io_mut();
        pio.set_platform_create_window(Some(create_window));
        pio.set_platform_destroy_window(Some(destroy_window));
        pio.set_platform_show_window(Some(show_window));
        pio.set_platform_set_window_pos(Some(set_window_pos));
        pio.set_platform_get_window_pos(Some(get_window_pos));
        pio.set_platform_set_window_size(Some(set_window_size));
        pio.set_platform_get_window_size(Some(get_window_size));
        pio.set_platform_get_window_framebuffer_scale(Some(get_framebuffer_scale));
        pio.set_platform_set_window_focus(Some(set_window_focus));
        pio.set_platform_get_window_focus(Some(get_window_focus));
        pio.set_platform_get_window_minimized(Some(get_window_minimized));
        pio.set_platform_set_window_title(Some(set_window_title));
        pio.set_platform_set_window_alpha(Some(set_window_alpha));
        ctx.main_viewport().set_platform_handle(&MAIN_HANDLE as *const u8 as *mut c_void);
    }
    apply_monitors(ctx, 0);
    ACTIVE.store(true, Ordering::Release);
}

fn apply_monitors(ctx: &mut imgui::Context, seen: u64) -> u64 {
    let (generation, list) = {
        let m = MONITORS.lock().unwrap();
        (m.0, m.1.clone())
    };
    if generation == seen {
        return seen;
    }
    let v2 = |p: [f32; 2]| sys::ImVec2_c { x: p[0], y: p[1] };
    let mut monitors: Vec<sys::ImGuiPlatformMonitor> = list
        .iter()
        .map(|m| sys::ImGuiPlatformMonitor {
            MainPos: v2(m.pos),
            MainSize: v2(m.size),
            WorkPos: v2(m.work_pos),
            WorkSize: v2(m.work_size),
            DpiScale: 1.0,
            PlatformHandle: std::ptr::null_mut(),
        })
        .collect();
    // Dear ImGui needs one monitor: the game window's area when the host knows no screens.
    if monitors.is_empty() {
        let s = main_surface().map_or(State { pos: [0.0; 2], size: [1.0; 2], ..BLANK }, |s| s.get());
        monitors.push(sys::ImGuiPlatformMonitor {
            MainPos: v2(s.pos),
            MainSize: v2([s.size[0].max(1.0), s.size[1].max(1.0)]),
            WorkPos: v2(s.pos),
            WorkSize: v2([s.size[0].max(1.0), s.size[1].max(1.0)]),
            DpiScale: 1.0,
            PlatformHandle: std::ptr::null_mut(),
        });
    }
    // SAFETY: the monitors carry no platform handle.
    unsafe { ctx.platform_io_mut().set_monitors(&monitors) };
    generation
}

const BLANK: State = State {
    pos: [0.0; 2],
    size: [0.0; 2],
    scale: 1.0,
    focused: false,
    minimized: false,
    hidden: false,
    created: false,
    moved: false,
    resized: false,
    close: false,
};

/// Before a frame: the host's moves, resizes and close requests become Dear ImGui's, and its monitor list is current.
pub fn begin_frame(ctx: &mut imgui::Context) {
    thread_local! {
        static SEEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    SEEN.with(|s| s.set(apply_monitors(ctx, s.get())));
    for vp in ctx.platform_io_mut().viewports_iter_mut() {
        if vp.is_main() {
            continue;
        }
        let Some(s) = surface(vp.id().raw()) else { continue };
        let (moved, resized, close) = s.update(|st| (std::mem::take(&mut st.moved), std::mem::take(&mut st.resized), std::mem::take(&mut st.close)));
        if moved {
            vp.set_platform_request_move(true);
        }
        if resized {
            vp.set_platform_request_resize(true);
        }
        if close {
            vp.set_platform_request_close(true);
        }
    }
}

/// After the main viewport is drawn: creates, moves and destroys the native windows to match Dear ImGui's viewports.
pub fn end_frame(ctx: &mut imgui::Context) {
    ctx.update_platform_windows();
}

/// The viewports with a window to draw into: not the game window's.
pub fn secondary(ctx: &imgui::Context) -> impl Iterator<Item = (&Viewport, Arc<Surface>)> {
    ctx.platform_io().viewports_iter().filter(|vp| !vp.is_main()).filter_map(|vp| surface(vp.id().raw()).map(|s| (vp, s)))
}

/// With the context: closes every native window and forgets them.
pub fn shutdown(ctx: &mut imgui::Context) {
    let _ = ctx.destroy_platform_windows();
    SURFACES.lock().unwrap().take();
    ACTIVE.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(x: f32, y: f32, w: f32, h: f32) -> Monitor {
        Monitor { pos: [x, y], size: [w, h], work_pos: [x, y + 25.0], work_size: [w, h - 25.0] }
    }

    #[test]
    fn a_window_on_a_screen_stays() {
        let m = [screen(0.0, 0.0, 1920.0, 1080.0), screen(1920.0, 0.0, 1280.0, 720.0)];
        assert_eq!(clamp_to_monitors([2000.0, 100.0], [400.0, 300.0], &m), ([2000.0, 100.0], false));
    }

    #[test]
    fn a_window_on_a_gone_screen_moves_to_the_nearest() {
        let m = [screen(0.0, 0.0, 1920.0, 1080.0)];
        let (p, moved) = clamp_to_monitors([2400.0, 100.0], [400.0, 300.0], &m);
        assert!(moved);
        assert_eq!(p, [1520.0, 100.0]);
        let (p, moved) = clamp_to_monitors([-900.0, -600.0], [400.0, 300.0], &m);
        assert!(moved);
        assert_eq!(p, [0.0, 25.0]);
    }

    #[test]
    fn a_window_larger_than_the_screen_starts_at_its_corner() {
        let m = [screen(0.0, 0.0, 800.0, 600.0)];
        assert_eq!(clamp_to_monitors([5000.0, 5000.0], [1000.0, 900.0], &m), ([0.0, 25.0], true));
    }

    struct Recorder(Mutex<Vec<String>>);

    impl Host for Recorder {
        fn create(&self, surface: &Arc<Surface>, spec: &Spec) {
            self.0.lock().unwrap().push(format!("create {:?}", spec.pos));
            surface.update(|st| st.created = true);
        }
        fn destroy(&self, _id: u32) {
            self.0.lock().unwrap().push("destroy".into());
        }
        fn show(&self, _id: u32, _focus: bool) {
            self.0.lock().unwrap().push("show".into());
        }
        fn set_frame(&self, _id: u32, pos: [f32; 2], size: [f32; 2]) {
            self.0.lock().unwrap().push(format!("frame {pos:?} {size:?}"));
        }
        fn focus(&self, _id: u32) {}
        fn set_title(&self, _id: u32, title: &str) {
            self.0.lock().unwrap().push(format!("title {title}"));
        }
        fn set_alpha(&self, _id: u32, _alpha: f32) {}
    }

    /// Dear ImGui against a recording host, no windows: a window placed outside the game window gets a native window
    /// at the position it asked for, its draw data, and is destroyed with the context.
    #[test]
    fn a_window_outside_the_game_window_becomes_a_native_window() {
        static HOST: Recorder = Recorder(Mutex::new(Vec::new()));
        set_monitors(vec![screen(0.0, 0.0, 1920.0, 1080.0)]);
        install_host(&HOST, [100.0, 100.0], [800.0, 600.0], 2.0);
        let mut ctx = imgui::Context::create();
        let flags = ctx.io().config_flags() | ConfigFlags::DOCKING_ENABLE;
        ctx.io_mut().set_config_flags(flags);
        enable(&mut ctx);
        let _ = ctx.set_ini_filename(None::<String>);
        ctx.font_atlas().try_claim_legacy_renderer().unwrap().build();
        let mut drawn = 0;
        for _ in 0..4 {
            ctx.io_mut().set_display_size([800.0, 600.0]);
            ctx.io_mut().set_delta_time(1.0 / 60.0);
            begin_frame(&mut ctx);
            let ui = ctx.frame();
            ui.window("Outside").position([1300.0, 200.0], imgui::Condition::Always).size([300.0, 200.0], imgui::Condition::Always).build(|| ui.text("hello"));
            ui.window("Inside").position([150.0, 150.0], imgui::Condition::Always).size([200.0, 100.0], imgui::Condition::Always).build(|| ui.text("hello"));
            let _ = ctx.render_legacy();
            end_frame(&mut ctx);
            drawn = secondary(&ctx).filter(|(vp, _)| !vp.draw_data().is_null() && unsafe { (*vp.draw_data()).TotalVtxCount } > 0).count();
        }
        assert_eq!(secondary(&ctx).count(), 1);
        assert_eq!(drawn, 1);
        let (vp, s) = secondary(&ctx).next().unwrap();
        assert_eq!(vp.pos(), [1300.0, 200.0]);
        assert_eq!(s.get().pos, [1300.0, 200.0]);
        assert_eq!(main_origin(), [100.0, 100.0]);
        shutdown(&mut ctx);
        let log = HOST.0.lock().unwrap().join("\n");
        assert!(log.contains("create [1300.0, 200.0]"), "{log}");
        assert!(log.contains("title Outside"), "{log}");
        assert!(log.contains("destroy"), "{log}");
        assert!(!active());
    }

    #[test]
    fn the_layout_file_is_seeded_once() {
        let dir = std::env::temp_dir().join(format!("nx_layout_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("editor_layout.ini");
        std::fs::write(&plain, "[Window][A]\nPos=1,2\n").unwrap();
        let own = layout_file(&plain);
        assert_eq!(own.file_name().unwrap(), "editor_layout_viewports.ini");
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "[Window][A]\nPos=1,2\n");
        std::fs::write(&plain, "[Window][B]\n").unwrap();
        std::fs::write(&own, "mine").unwrap();
        assert_eq!(std::fs::read_to_string(layout_file(&plain)).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
