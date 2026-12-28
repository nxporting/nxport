// The Windows host of the workspace's viewports (host/workspace/viewports.rs): the native windows of the Dear ImGui windows
// dragged out of the game window, made with SDL3. SDL's window calls run on the process main thread (display_sdl.rs): the
// Dear ImGui thread posts jobs to a queue that the main thread's event loop runs in order, and the loop reads every
// window's frame and state back into the shared surfaces. Each extra window's HWND is presented to by the Vulkan backend
// (gpu/vulkan/overlay/extra.rs), which holds a swapchain on it until it has let go (`set_gpu`).
//
// Platform space is the desktop's SDL coordinates in points: SDL's pixels divided by the game window's display scale, the
// scale the workspace lays out in (host/display_sdl.rs window_scale). One scale serves every window.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use sdl3::keyboard::TextInputUtil;
use sdl3::sys::video::{SDL_WINDOW_HIDDEN, SDL_WINDOW_INPUT_FOCUS, SDL_WINDOW_MINIMIZED, SDL_WINDOW_OCCLUDED};
use sdl3::video::{Window, WindowFlags, WindowPos};
use sdl3::VideoSubsystem;

use crate::host::workspace::viewports::{self as shared, Host, Monitor, Spec, Surface};

/// What a surface keeps of its window for the Vulkan backend: the HWND, 0 until the window exists.
pub struct Native {
    hwnd: AtomicUsize,
}

/// The HWND of a surface's window, 0 while it is not made yet.
pub fn hwnd_of(surface: &Surface) -> usize {
    surface.native::<Native>().map_or(0, |n| n.hwnd.load(Ordering::Acquire))
}

/// The ids of the windows the Vulkan backend still holds a swapchain on: their windows are closed after it lets go.
static GPU: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

/// The Vulkan backend holds (or no longer holds) a swapchain on the window of viewport `id`.
pub fn set_gpu(id: u32, holds: bool) {
    let mut g = GPU.lock().unwrap();
    let set = g.get_or_insert_with(HashSet::new);
    if holds {
        set.insert(id);
    } else {
        set.remove(&id);
    }
}

fn gpu_holds(id: u32) -> bool {
    GPU.lock().unwrap().as_ref().is_some_and(|s| s.contains(&id))
}

/// Work for the main thread. It runs in the order it was posted; a job that is not ready yet (false) holds the ones
/// behind it, which keeps a window's creation behind the closing of an earlier one of the same viewport.
type Job = Box<dyn FnMut(&mut Side) -> bool + Send>;

static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

fn post(job: impl FnMut(&mut Side) -> bool + Send + 'static) {
    JOBS.lock().unwrap().push(Box::new(job));
}

/// An extra window and the frame last given to or read from it (SDL's pixels): a difference to the live frame is the
/// user's move.
struct Extra {
    window: Window,
    surface: Arc<Surface>,
    applied: ([i32; 2], [i32; 2]),
}

/// The main thread's windows.
struct Side {
    video: VideoSubsystem,
    text: TextInputUtil,
    main: *mut sdl3::sys::video::SDL_Window,
    main_id: u32,
    windows: HashMap<u32, Extra>,
    /// SDL's window ids to viewport ids.
    by_sdl: HashMap<u32, u32>,
}

thread_local! {
    static SIDE: RefCell<Option<Side>> = const { RefCell::new(None) };
}

fn scale() -> f32 {
    crate::host::display::window_scale() as f32
}

fn pts(px: [i32; 2]) -> [f32; 2] {
    let k = scale();
    [px[0] as f32 / k, px[1] as f32 / k]
}

fn px(pts: [f32; 2]) -> [i32; 2] {
    let k = scale();
    [(pts[0] * k).round() as i32, (pts[1] * k).round() as i32]
}

fn frame(window: &Window) -> ([i32; 2], [i32; 2]) {
    let (x, y) = window.position();
    let (w, h) = window.size();
    ([x, y], [w as i32, h as i32])
}

fn hwnd(window: &Window) -> usize {
    // SAFETY: the properties of a live window.
    unsafe {
        use sdl3::sys::{properties::SDL_GetPointerProperty, video};
        let props = video::SDL_GetWindowProperties(window.raw());
        SDL_GetPointerProperty(props, video::SDL_PROP_WINDOW_WIN32_HWND_POINTER, std::ptr::null_mut()) as usize
    }
}

/// Starts the host for the game window (main thread, once the window is up): its frame and the screens are followed from
/// now on, and viewports can use the host.
pub fn install_main(video: VideoSubsystem, window: &Window) {
    let (pos, size) = frame(window);
    let surface = shared::install_host(&HOST, pts(pos), pts(size), scale());
    surface.update(|s| s.focused = window.has_input_focus());
    refresh_monitors(&video);
    let text = video.text_input();
    SIDE.with(|s| {
        *s.borrow_mut() = Some(Side { video, text, main: window.raw(), main_id: window.id(), windows: HashMap::new(), by_sdl: HashMap::new() })
    });
}

/// The screens, as monitors: SDL's desktop bounds and usable areas.
pub fn refresh_monitors(video: &VideoSubsystem) {
    let k = scale();
    let monitors = video
        .displays()
        .unwrap_or_default()
        .iter()
        .filter_map(|d| {
            let (b, u) = (d.get_bounds().ok()?, d.get_usable_bounds().ok()?);
            Some(Monitor {
                pos: [b.x() as f32 / k, b.y() as f32 / k],
                size: [b.width() as f32 / k, b.height() as f32 / k],
                work_pos: [u.x() as f32 / k, u.y() as f32 / k],
                work_size: [u.width() as f32 / k, u.height() as f32 / k],
            })
        })
        .collect();
    shared::set_monitors(monitors);
}

/// The main thread's loop, every pass: runs the posted jobs and brings every surface up to date with its window.
pub fn pump(main: &Window) {
    SIDE.with(|cell| {
        let mut side = cell.borrow_mut();
        let Some(side) = side.as_mut() else { return };
        // A job may post more: they wait for the next pass.
        let mut jobs = std::mem::take(&mut *JOBS.lock().unwrap());
        let mut done = 0;
        while done < jobs.len() && jobs[done](side) {
            done += 1;
        }
        if done < jobs.len() {
            let mut queue = JOBS.lock().unwrap();
            jobs.drain(..done);
            jobs.append(&mut queue);
            *queue = jobs;
        }
        if let Some(s) = shared::main_surface() {
            let (pos, size) = frame(main);
            let (pos, size) = (pts(pos), pts(size));
            let focused = main.has_input_focus();
            s.update(|st| {
                st.pos = pos;
                st.size = size;
                st.scale = scale();
                st.focused = focused;
            });
        }
        for e in side.windows.values_mut() {
            follow(e);
        }
    });
}

/// Reads a window's frame and state into its surface: a frame other than the one last applied is the user's.
fn follow(e: &mut Extra) {
    let (pos, size) = frame(&e.window);
    let flags = e.window.window_flags().0;
    let has = |f: sdl3::sys::video::SDL_WindowFlags| flags & f.0 != 0;
    let k = scale();
    let (moved, resized) = (pos != e.applied.0, size != e.applied.1);
    e.applied = (pos, size);
    e.surface.update(|st| {
        st.scale = k;
        if moved {
            st.pos = pts(pos);
            st.moved = true;
        }
        if resized {
            st.size = pts(size);
            st.resized = true;
        }
        st.focused = has(SDL_WINDOW_INPUT_FOCUS);
        st.minimized = has(SDL_WINDOW_MINIMIZED);
        st.hidden = has(SDL_WINDOW_HIDDEN) || has(SDL_WINDOW_OCCLUDED);
    });
}

/// Whether SDL window `sdl_id` is one of the workspace's extra windows.
pub fn owns(sdl_id: u32) -> bool {
    SIDE.with(|s| s.borrow().as_ref().is_some_and(|side| side.by_sdl.contains_key(&sdl_id)))
}

/// An extra window's close button: Dear ImGui decides what closes.
pub fn close_requested(sdl_id: u32) {
    SIDE.with(|s| {
        let side = s.borrow();
        let Some(e) = side.as_ref().and_then(|side| side.by_sdl.get(&sdl_id).and_then(|id| side.windows.get(id))) else { return };
        e.surface.update(|st| st.close = true);
    });
}

/// Where an extra window's content area starts on the desktop (SDL's pixels).
pub fn position_px(sdl_id: u32) -> Option<(i32, i32)> {
    SIDE.with(|s| {
        let side = s.borrow();
        let side = side.as_ref()?;
        Some(side.windows.get(side.by_sdl.get(&sdl_id)?)?.window.position())
    })
}

struct SdlHost;

static HOST: SdlHost = SdlHost;

impl Host for SdlHost {
    fn create(&self, surface: &Arc<Surface>, spec: &Spec) {
        surface.set_native(Box::new(Native { hwnd: AtomicUsize::new(0) }));
        let (surface, spec) = (surface.clone(), *spec);
        post(move |side| {
            make_window(side, &surface, &spec);
            true
        });
    }

    fn destroy(&self, id: u32) {
        // Closed once the Vulkan backend has let go of its swapchain on the window.
        post(move |side| {
            if gpu_holds(id) {
                return false;
            }
            if let Some(e) = side.windows.remove(&id) {
                side.by_sdl.remove(&e.window.id());
                let _ = side.text.stop(&e.window);
            }
            true
        });
    }

    fn show(&self, id: u32, focus: bool) {
        post(move |side| {
            if let Some(e) = side.windows.get_mut(&id) {
                // Shown without taking the keyboard, for windows that appear under the mouse (tooltips, popups).
                if !focus {
                    sdl3::hint::set("SDL_WINDOW_ACTIVATE_WHEN_SHOWN", "0");
                }
                e.window.show();
                if !focus {
                    sdl3::hint::set("SDL_WINDOW_ACTIVATE_WHEN_SHOWN", "1");
                }
            }
            true
        });
    }

    fn set_frame(&self, id: u32, pos: [f32; 2], size: [f32; 2]) {
        post(move |side| {
            if let Some(e) = side.windows.get_mut(&id) {
                let (p, s) = (px(pos), px(size));
                let _ = e.window.set_size(s[0].max(1) as u32, s[1].max(1) as u32);
                e.window.set_position(WindowPos::Positioned(p[0]), WindowPos::Positioned(p[1]));
                // What the window ended up at is read back by `follow`: a frame the system changed reaches Dear ImGui.
                e.applied = (p, s);
            }
            true
        });
    }

    fn focus(&self, id: u32) {
        post(move |side| {
            if let Some(e) = side.windows.get_mut(&id) {
                e.window.raise();
            }
            true
        });
    }

    fn set_title(&self, id: u32, title: &str) {
        let title = title.to_string();
        post(move |side| {
            if let Some(e) = side.windows.get_mut(&id) {
                let _ = e.window.set_title(&title);
            }
            true
        });
    }

    fn set_alpha(&self, id: u32, alpha: f32) {
        post(move |side| {
            if let Some(e) = side.windows.get_mut(&id) {
                let _ = e.window.set_opacity(alpha);
            }
            true
        });
    }
}

/// Makes the native window of a viewport (main thread), hidden until it is shown.
fn make_window(side: &mut Side, surface: &Arc<Surface>, spec: &Spec) {
    let st = surface.get();
    let (p, s) = (px(st.pos), px(st.size));
    let mut flags = WindowFlags::HIDDEN | WindowFlags::RESIZABLE | WindowFlags::HIGH_PIXEL_DENSITY;
    if !spec.decorated {
        flags |= WindowFlags::BORDERLESS;
    }
    if spec.no_taskbar {
        flags |= WindowFlags::UTILITY;
    }
    if spec.top_most {
        flags |= WindowFlags::ALWAYS_ON_TOP;
    }
    let mut builder = side.video.window("", s[0].max(1) as u32, s[1].max(1) as u32);
    builder.set_flags(flags).position(p[0], p[1]);
    let Ok(window) = builder.build() else { return };
    // Owned by the game window: above it, minimized with it.
    // SAFETY: both windows are live and made on this thread.
    unsafe { sdl3::sys::video::SDL_SetWindowParent(window.raw(), side.main) };
    let _ = side.text.start(&window);
    let applied = frame(&window);
    let id = surface.id;
    side.by_sdl.insert(window.id(), id);
    let handle = hwnd(&window);
    let mut e = Extra { window, surface: surface.clone(), applied };
    // The system placed the window where it could (a frame it may not have): Dear ImGui is told.
    if applied.0 != p {
        e.surface.update(|st| {
            st.pos = pts(applied.0);
            st.moved = true;
        });
    }
    if applied.1 != s {
        e.surface.update(|st| {
            st.size = pts(applied.1);
            st.resized = true;
        });
    }
    follow(&mut e);
    if let Some(n) = surface.native::<Native>() {
        n.hwnd.store(handle, Ordering::Release);
    }
    surface.update(|st| st.created = handle != 0);
    side.windows.insert(id, e);
}
