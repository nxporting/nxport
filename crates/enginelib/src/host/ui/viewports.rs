// The macOS host of the workspace's viewports (host/workspace/viewports.rs): the native windows of the Dear ImGui windows
// dragged out of the game window. AppKit objects live on the main thread; the Dear ImGui thread posts work to it
// (libdispatch's main queue) and its window events update the shared surfaces. Each extra window has a CAMetalLayer made
// on the Dear ImGui thread, which draws the viewport's draw data into it after the game window's.
//
// Platform space is points from the top left of the primary screen, y down.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSBackingStoreType, NSEvent, NSResponder, NSScreen, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowDelegate, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_metal::{MTLCommandBuffer, MTLCommandQueue, MTLDevice, MTLPixelFormat};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer, CATransaction};

use super::renderer::Renderer;
use crate::host::workspace::viewports::{self as shared, Host, Monitor, Spec, Surface};
use crate::host::workspace::{push_input, InputEvent};

/// Where an extra window is drawn: its layer, and how many of its frames wait for the display.
struct Layer {
    layer: Retained<CAMetalLayer>,
    waiting: Arc<AtomicI32>,
}

// SAFETY: a CAMetalLayer is thread-agnostic (nextDrawable and its properties may be used from any thread).
unsafe impl Send for Layer {}
unsafe impl Sync for Layer {}

type Device = Retained<ProtocolObject<dyn MTLDevice>>;
static DEVICE: OnceLock<Device> = OnceLock::new();

/// The Metal device the extra windows' layers use (the overlay's), before the first viewport is made.
pub fn use_device(device: &ProtocolObject<dyn MTLDevice>) {
    let _ = DEVICE.set(device.retain());
}

// libdispatch's main queue: AppKit work is posted to it from the Dear ImGui thread.
extern "C" {
    static _dispatch_main_q: u8;
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

type Job = Box<dyn FnOnce(MainThreadMarker) + Send>;

pub(crate) fn on_main(f: impl FnOnce(MainThreadMarker) + Send + 'static) {
    extern "C" fn run(context: *mut c_void) {
        // SAFETY: made by Box::into_raw below.
        let job = unsafe { Box::from_raw(context as *mut Job) };
        if let Some(mtm) = MainThreadMarker::new() {
            job(mtm);
        }
    }
    let job: Box<Job> = Box::new(Box::new(f));
    // SAFETY: the main queue is a process-lifetime object; `run` frees the job.
    unsafe { dispatch_async_f(&raw const _dispatch_main_q as *const c_void, Box::into_raw(job) as *mut c_void, run) };
}

/// The main thread's windows.
struct Side {
    main: Retained<NSWindow>,
    observer: Retained<Observer>,
    windows: HashMap<u32, Retained<ViewportWindow>>,
    by_window: HashMap<usize, u32>,
    /// The frame last given to each window (content area): a notification that shows it is our own move.
    applied: HashMap<u32, ([f32; 2], [f32; 2])>,
}

thread_local! {
    static SIDE: RefCell<Option<Side>> = const { RefCell::new(None) };
}

/// Runs `f` on the main thread's windows. AppKit delivers window notifications while its calls run, and `changed`
/// takes this too: calls that may notify are made outside `f` (on Retained handles taken out of it).
fn with_side<R>(f: impl FnOnce(&mut Side) -> R) -> Option<R> {
    SIDE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

fn primary_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm).firstObject().map_or(0.0, |s| s.frame().size.height)
}

/// A window's content area, platform space.
fn content_rect(mtm: MainThreadMarker, w: &NSWindow) -> ([f32; 2], [f32; 2]) {
    let Some(v) = w.contentView() else { return ([0.0; 2], [0.0; 2]) };
    let r = w.convertRectToScreen(v.convertRect_toView(v.bounds(), None));
    ([r.origin.x as f32, (primary_height(mtm) - r.origin.y - r.size.height) as f32], [r.size.width as f32, r.size.height as f32])
}

fn content_in_cocoa(mtm: MainThreadMarker, pos: [f32; 2], size: [f32; 2]) -> NSRect {
    NSRect::new(
        NSPoint::new(pos[0] as f64, primary_height(mtm) - pos[1] as f64 - size[1] as f64),
        NSSize::new(size[0] as f64, size[1] as f64),
    )
}

/// Frames are rounded to device pixels: positions closer than this are the same.
fn differs(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() > 0.5 || (a[1] - b[1]).abs() > 0.5
}

/// The mouse of an event in platform space.
pub fn screen_point(e: &NSEvent) -> Option<[f32; 2]> {
    let mtm = MainThreadMarker::new()?;
    let w = e.window(mtm)?;
    let p = w.convertPointToScreen(e.locationInWindow());
    Some([p.x as f32, (primary_height(mtm) - p.y) as f32])
}

/// The screens, as monitors: the game window's alone while it is full screen (the others are other Spaces).
fn refresh_monitors(mtm: MainThreadMarker, main: &NSWindow) {
    let ph = primary_height(mtm);
    let full = main.styleMask().contains(NSWindowStyleMask::FullScreen);
    let own = main.screen();
    let monitors: Vec<Monitor> = NSScreen::screens(mtm)
        .iter()
        .filter(|s| !full || own.as_ref().is_none_or(|o| std::ptr::eq(&**o, &**s)))
        .map(|s| {
            let (f, v) = (s.frame(), s.visibleFrame());
            Monitor {
                pos: [f.origin.x as f32, (ph - f.origin.y - f.size.height) as f32],
                size: [f.size.width as f32, f.size.height as f32],
                work_pos: [v.origin.x as f32, (ph - v.origin.y - v.size.height) as f32],
                work_size: [v.size.width as f32, v.size.height as f32],
            }
        })
        .collect();
    shared::set_monitors(monitors);
}

/// Names of the notifications every window's state follows.
const NOTES: &[&str] = &[
    "NSWindowDidMoveNotification",
    "NSWindowDidResizeNotification",
    "NSWindowDidChangeScreenNotification",
    "NSWindowDidChangeBackingPropertiesNotification",
    "NSWindowDidBecomeKeyNotification",
    "NSWindowDidResignKeyNotification",
    "NSWindowDidMiniaturizeNotification",
    "NSWindowDidDeminiaturizeNotification",
    "NSWindowDidChangeOcclusionStateNotification",
    "NSWindowDidEnterFullScreenNotification",
    "NSWindowDidExitFullScreenNotification",
];

fn observe(observer: &Observer, object: Option<&NSWindow>, names: &[&str]) {
    // SAFETY: the observer implements windowChanged: and outlives the registration (the Side holds it).
    unsafe {
        let center: *mut AnyObject = msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
        for name in names {
            let name = NSString::from_str(name);
            let _: () = msg_send![center, addObserver: observer, selector: sel!(windowChanged:), name: &*name, object: object];
        }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Observer does not implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct Observer;

    unsafe impl NSObjectProtocol for Observer {}

    impl Observer {
        #[unsafe(method(windowChanged:))]
        fn window_changed(&self, note: &NSNotification) {
            changed(MainThreadMarker::from(self), note);
        }
    }

    unsafe impl NSWindowDelegate for Observer {
        // The close button asks Dear ImGui; it hides the window (or not) and the viewport goes away.
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, sender: &NSWindow) -> bool {
            let ptr = sender as *const NSWindow as usize;
            if let Some(s) = with_side(|side| side.by_window.get(&ptr).copied()).flatten().and_then(shared::surface) {
                s.update(|st| st.close = true);
            }
            false
        }
    }
);

/// A window or screen event: the surface of the window it names is brought up to date.
fn changed(mtm: MainThreadMarker, note: &NSNotification) {
    let name = note.name().to_string();
    let object = note.object();
    let Some(()) = with_side(|side| {
        let Some(obj) = object else { return };
        let ptr = Retained::as_ptr(&obj) as usize;
        let is_main = ptr == Retained::as_ptr(&side.main) as usize;
        let id = side.by_window.get(&ptr).copied();
        let window: &NSWindow = if is_main {
            &side.main
        } else if let Some(w) = id.and_then(|i| side.windows.get(&i)) {
            w
        } else {
            return;
        };
        let surface = if is_main { shared::main_surface() } else { id.and_then(shared::surface) };
        let Some(surface) = surface else { return };
        let (pos, size) = content_rect(mtm, window);
        let scale = window.backingScaleFactor() as f32;
        let echo = id.and_then(|i| side.applied.get(&i).copied());
        let mut applied = None;
        surface.update(|st| {
            st.scale = scale;
            match echo {
                // Our own frame coming back is not the user's move.
                Some((p, s)) => {
                    if differs(pos, p) {
                        st.pos = pos;
                        st.moved = true;
                        applied = Some((pos, s));
                    }
                    if differs(size, s) {
                        st.size = size;
                        st.resized = true;
                        applied = Some((applied.map_or(p, |a| a.0), size));
                    }
                }
                None => {
                    st.pos = pos;
                    st.size = size;
                }
            }
            match name.as_str() {
                "NSWindowDidBecomeKeyNotification" => st.focused = true,
                "NSWindowDidResignKeyNotification" => st.focused = false,
                "NSWindowDidMiniaturizeNotification" => st.minimized = true,
                "NSWindowDidDeminiaturizeNotification" => st.minimized = false,
                "NSWindowDidChangeOcclusionStateNotification" => {
                    // NSWindowOcclusionStateVisible = 1 << 1.
                    let state: usize = unsafe { msg_send![window, occlusionState] };
                    st.hidden = state & 2 == 0;
                }
                _ => {}
            }
        });
        if let (Some(a), Some(i)) = (applied, id) {
            side.applied.insert(i, a);
        }
        if is_main && name.contains("FullScreen") {
            refresh_monitors(mtm, &side.main);
        }
    }) else {
        return;
    };
    if name == "NSApplicationDidChangeScreenParametersNotification" {
        if let Some(main) = with_side(|s| s.main.clone()) {
            refresh_monitors(mtm, &main);
        }
    }
}

define_class!(
    // SAFETY: NSWindow's subclassing requirements are met (it only answers whether it may become key) and
    // ViewportWindow does not implement Drop.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct ViewportWindow;

    unsafe impl NSObjectProtocol for ViewportWindow {}

    impl ViewportWindow {
        // A borderless window is not key by default; the tool windows take the keyboard.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }
    }
);

define_class!(
    // SAFETY: NSView has no subclassing requirements and ViewportView does not implement Drop.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct ViewportView;

    unsafe impl NSObjectProtocol for ViewportView {}

    impl ViewportView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            mouse(e, Some((0, true)));
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            mouse(e, Some((0, false)));
        }
        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, e: &NSEvent) {
            mouse(e, Some((1, true)));
        }
        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, e: &NSEvent) {
            mouse(e, Some((1, false)));
        }
        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, e: &NSEvent) {
            mouse(e, Some((2, true)));
        }
        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, e: &NSEvent) {
            mouse(e, Some((2, false)));
        }
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            mouse(e, None);
        }
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            mouse(e, None);
        }
        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, e: &NSEvent) {
            mouse(e, None);
        }
        #[unsafe(method(otherMouseDragged:))]
        fn other_mouse_dragged(&self, e: &NSEvent) {
            mouse(e, None);
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            crate::host::ui::controls::workspace_scroll(e);
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            crate::host::ui::controls::workspace_key_down(e);
        }
        #[unsafe(method(keyUp:))]
        fn key_up(&self, e: &NSEvent) {
            crate::host::ui::controls::workspace_key(e, false);
        }
        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, e: &NSEvent) {
            crate::host::ui::controls::workspace_mods(e);
        }
    }
);

fn mouse(e: &NSEvent, button: Option<(u8, bool)>) {
    if let Some([x, y]) = screen_point(e) {
        push_input(InputEvent::MouseScreen(x, y));
    }
    if let Some((b, down)) = button {
        push_input(InputEvent::MouseButton(b, down));
    }
}

struct MacHost;

static HOST: MacHost = MacHost;

impl Host for MacHost {
    fn create(&self, surface: &Arc<Surface>, spec: &Spec) {
        let Some(device) = DEVICE.get() else { return };
        let st = surface.get();
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(true);
        layer.setOpaque(true);
        layer.setDrawableSize(NSSize::new((st.size[0] * st.scale) as f64, (st.size[1] * st.scale) as f64));
        // This thread has no run loop to commit its changes to layers: uncommitted, the window stays white.
        CATransaction::flush();
        let handle = Layer { layer: layer.clone(), waiting: Arc::new(AtomicI32::new(0)) };
        surface.set_native(Box::new(handle));
        let (surface, spec) = (surface.clone(), *spec);
        on_main(move |mtm| make_window(mtm, &surface, &spec));
    }

    fn destroy(&self, id: u32) {
        on_main(move |_| {
            let Some((w, main, observer)) = with_side(|side| {
                let w = side.windows.remove(&id)?;
                side.by_window.remove(&(Retained::as_ptr(&w) as usize));
                side.applied.remove(&id);
                Some((w, side.main.clone(), side.observer.clone()))
            })
            .flatten() else {
                return;
            };
            // SAFETY: the child belongs to the game window; the observer was registered for this window.
            unsafe {
                main.removeChildWindow(&w);
                let center: *mut AnyObject = msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
                let _: () = msg_send![center, removeObserver: &*observer, name: None::<&NSString>, object: &*w];
            }
            w.setDelegate(None);
            w.orderOut(None);
            w.close();
        });
    }

    fn show(&self, id: u32, focus: bool) {
        on_main(move |_| {
            if let Some(w) = window_of(id) {
                if focus {
                    w.makeKeyAndOrderFront(None);
                } else {
                    w.orderFront(None);
                }
            }
        });
    }

    fn set_frame(&self, id: u32, pos: [f32; 2], size: [f32; 2]) {
        on_main(move |mtm| {
            let Some(w) = with_side(|side| {
                side.applied.insert(id, (pos, size));
                side.windows.get(&id).cloned()
            })
            .flatten() else {
                return;
            };
            let frame = w.frameRectForContentRect(content_in_cocoa(mtm, pos, size));
            w.setFrame_display(frame, true);
        });
    }

    fn focus(&self, id: u32) {
        self.show(id, true);
    }

    fn set_title(&self, id: u32, title: &str) {
        let title = title.to_string();
        on_main(move |_| {
            if let Some(w) = window_of(id) {
                w.setTitle(&NSString::from_str(&title));
            }
        });
    }

    fn set_alpha(&self, id: u32, alpha: f32) {
        on_main(move |_| {
            if let Some(w) = window_of(id) {
                w.setAlphaValue(alpha as f64);
            }
        });
    }
}

fn window_of(id: u32) -> Option<Retained<ViewportWindow>> {
    with_side(|side| side.windows.get(&id).cloned()).flatten()
}

/// Makes the native window of a viewport (main thread).
fn make_window(mtm: MainThreadMarker, surface: &Arc<Surface>, spec: &Spec) {
    let Some(layer) = surface.native::<Layer>().map(|l| l.layer.clone()) else { return };
    let st = surface.get();
    let content = content_in_cocoa(mtm, st.pos, st.size);
    let style = if spec.decorated {
        NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable | NSWindowStyleMask::Miniaturizable
    } else {
        NSWindowStyleMask::Borderless
    };
    let window: Retained<ViewportWindow> = unsafe {
        msg_send![ViewportWindow::alloc(mtm), initWithContentRect: content, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
    };
    // SAFETY: the window is owned here, not by AppKit's close.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setAcceptsMouseMovedEvents(true);
    window.setHasShadow(true);
    window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenAuxiliary);
    if spec.top_most {
        window.setLevel(objc2_app_kit::NSFloatingWindowLevel);
    }
    let view: Retained<ViewportView> = unsafe { msg_send![ViewportView::alloc(mtm), initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), content.size)] };
    view.setWantsLayer(true);
    view.setLayer(Some(&layer));
    window.setContentView(Some(&view));
    window.makeFirstResponder(Some(&view));
    let id = surface.id;
    let (scale, (pos, size)) = (window.backingScaleFactor() as f32, content_rect(mtm, &window));
    // Known to the notifications before the calls below can raise them.
    let Some((main, observer)) = with_side(|side| {
        side.by_window.insert(Retained::as_ptr(&window) as usize, id);
        side.applied.insert(id, (st.pos, st.size));
        side.windows.insert(id, window.clone());
        (side.main.clone(), side.observer.clone())
    }) else {
        return;
    };
    window.setDelegate(Some(ProtocolObject::from_ref(&*observer)));
    observe(&observer, Some(&window), NOTES);
    // SAFETY: both windows are live; the child is removed before it closes.
    unsafe { main.addChildWindow_ordered(&window, NSWindowOrderingMode::Above) };
    surface.update(|s| {
        s.scale = scale;
        // The system placed the window where it could (a frame it may not have): Dear ImGui is told.
        if differs(pos, st.pos) {
            s.pos = pos;
            s.moved = true;
        }
        if differs(size, st.size) {
            s.size = size;
            s.resized = true;
        }
        s.created = true;
    });
    with_side(|side| side.applied.insert(id, (pos, size)));
}

/// Starts the host for the game window (main thread, once the window is up): its position and screens are followed
/// from now on, and viewports can use the host.
pub fn install_main(mtm: MainThreadMarker, window: &NSWindow) {
    let observer: Retained<Observer> = unsafe { msg_send![Observer::alloc(mtm), init] };
    let (pos, size) = content_rect(mtm, window);
    let surface = shared::install_host(&HOST, pos, size, window.backingScaleFactor() as f32);
    surface.update(|s| s.focused = window.isKeyWindow());
    observe(&observer, Some(window), NOTES);
    observe(&observer, None, &["NSApplicationDidChangeScreenParametersNotification"]);
    refresh_monitors(mtm, window);
    SIDE.with(|s| {
        *s.borrow_mut() = Some(Side {
            main: window.retain(),
            observer,
            windows: HashMap::new(),
            by_window: HashMap::new(),
            applied: HashMap::new(),
        })
    });
}

/// Draws every extra window's viewport (Dear ImGui thread, after the game window's draw data is encoded and
/// `shared::end_frame`). A window that is covered or minimized, or has frames still waiting for its display, is
/// left for the next frame: the drawable queue never blocks this thread.
pub fn draw(ctx: &dear_imgui_rs::Context, renderer: &Renderer, queue: &ProtocolObject<dyn MTLCommandQueue>) {
    for (vp, surface) in shared::secondary(ctx) {
        let st = surface.get();
        let Some(layer) = surface.native::<Layer>() else { continue };
        if !st.created {
            continue;
        }
        if st.minimized || st.hidden {
            layer.waiting.store(0, Ordering::Relaxed);
            continue;
        }
        // A frame waits until the display shows it; two waiting leave the third drawable for the next.
        if layer.waiting.load(Ordering::Relaxed) >= 2 {
            continue;
        }
        let raw = vp.draw_data();
        if raw.is_null() {
            continue;
        }
        let (w, h) = ((vp.size()[0] * st.scale).round() as f64, (vp.size()[1] * st.scale).round() as f64);
        if w < 1.0 || h < 1.0 {
            continue;
        }
        let size = layer.layer.drawableSize();
        if size.width != w || size.height != h {
            layer.layer.setDrawableSize(NSSize::new(w, h));
            CATransaction::flush();
        }
        objc2::rc::autoreleasepool(|_| {
            let Some(drawable) = layer.layer.nextDrawable() else { return };
            let Some(cb) = queue.commandBuffer() else { return };
            // SAFETY: DrawData is a transparent wrapper of the pointer's type, valid until the next frame.
            let draw = unsafe { &*(raw as *const dear_imgui_rs::render::DrawData) };
            renderer.encode(draw, &cb, &drawable.texture(), Some([0.09, 0.09, 0.10, 1.0]));
            layer.waiting.fetch_add(1, Ordering::Relaxed);
            let waiting = layer.waiting.clone();
            let shown = block2::RcBlock::new(move |_: std::ptr::NonNull<ProtocolObject<dyn objc2_metal::MTLDrawable>>| {
                let _ = waiting.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some((n - 1).max(0)));
            });
            // SAFETY: the block lives as long as the drawable needs it.
            let d = ProtocolObject::<dyn objc2_metal::MTLDrawable>::from_ref(&*drawable);
            unsafe { objc2_metal::MTLDrawable::addPresentedHandler(d, block2::RcBlock::as_ptr(&shown)) };
            cb.presentDrawable(d);
            cb.commit();
        });
    }
}
