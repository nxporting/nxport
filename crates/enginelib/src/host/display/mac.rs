// In-process presentation: a window with a CAMetalLayer, owned by the process main thread
// (AppKit requires window/view creation and the event loop there), and a render thread that
// hands the Metal device/layer to gpu::metal, which presents on the guest's `nvnQueuePresentTexture`.
//
// CAMetalLayer itself is thread-agnostic (nextDrawable / encode / present may run anywhere); only
// the NSApplication run loop, NSWindow and NSView need the main thread. The guest therefore runs
// on its own thread (see main.rs) and talks to this module through `notify_present`.
//
// Set --headless to skip the window entirely.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSControlStateValueOff,
    NSControlStateValueOn, NSMenuItemValidation, NSWindow, NSWindowStyleMask,
};
use objc2_app_kit::{NSApplicationDelegate, NSMenu, NSMenuItem};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_metal::{MTLCreateSystemDefaultDevice, MTLPixelFormat};
use objc2_quartz_core::CAMetalLayer;

static WINDOW_UP: AtomicBool = AtomicBool::new(false);

/// True once the window and layer exist (presents before that are dropped).
pub fn window_up() -> bool {
    WINDOW_UP.load(Ordering::Acquire)
}

pub fn headless() -> bool {
    crate::settings::get().display.headless
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and AppDelegate does not implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    impl AppDelegate {
        /// The game window moved to a display of another pixel density (NSWindowDidChangeBackingPropertiesNotification).
        #[unsafe(method(backingChanged:))]
        fn backing_changed(&self, _note: &NSNotification) {
            if let Some(w) = game_window(MainThreadMarker::from(self)) {
                set_window_scale(w.backingScaleFactor());
            }
        }

        /// The game window was covered or uncovered (NSWindowDidChangeOcclusionStateNotification).
        #[unsafe(method(occlusionChanged:))]
        fn occlusion_changed(&self, _note: &NSNotification) {
            if let Some(w) = game_window(MainThreadMarker::from(self)) {
                // NSWindowOcclusionStateVisible = 1 << 1.
                let state: usize = unsafe { msg_send![&w, occlusionState] };
                crate::gpu::metal::display_link::set_window_visible(state & 2 != 0);
            }
        }

        // Timer (twice a second): the window title (with the presented frame rate if asked for), the display's refresh
        // rate, and the layer's presentation (vsync, low latency) from the Display menu.
        #[unsafe(method(updateTitle:))]
        fn update_title(&self, _timer: &objc2::runtime::AnyObject) {
            let mtm = MainThreadMarker::from(self);
            if let Some(w) = game_window(mtm) {
                crate::host::live::set_full_screen(w.styleMask().contains(NSWindowStyleMask::FullScreen));
            }
            let fps = if crate::settings::get().graphics.gpu == crate::settings::GpuBackend::Vulkan {
                crate::gpu::vulkan::display_fps()
            } else {
                crate::gpu::metal::display_fps()
            };
            let app_name = crate::profile::app_title();
            let title = if fps > 0.0 && crate::host::live::fps_in_title() {
                format!("{app_name}  |  {:.0} fps", fps)
            } else {
                app_name.to_string()
            };
            for w in NSApplication::sharedApplication(mtm).windows().iter() {
                if w.title().to_string().starts_with(app_name) {
                    w.setTitle(&NSString::from_str(&title));
                    // The display the window is on (it may have moved): with vsync the display paces at its rate.
                    if let Some(screen) = w.screen() {
                        crate::host::live::set_refresh_rate(screen.maximumFramesPerSecond() as f32);
                    }
                }
            }
            update_layer();
            static LOGGED: AtomicBool = AtomicBool::new(false);
            if fps > 0.0 && !LOGGED.swap(true, Ordering::Relaxed) {
                println!("[+] Display: window title now \"{}\"", title);
            }
        }

        // Every menu item (host/menu/mod.rs) by its tag.
        #[unsafe(method(menuCommand:))]
        fn menu_command(&self, sender: &NSMenuItem) {
            let mtm = MainThreadMarker::from(self);
            match crate::host::menu::command(sender.tag() as u16) {
                Ok(_) => {}
                Err(crate::host::menu::Action::FullScreen) => {
                    if let Some(w) = game_window(mtm) {
                        w.toggleFullScreen(None);
                    }
                }
                Err(crate::host::menu::Action::Size(h)) => set_window_height(mtm, h as f64),
                Err(crate::host::menu::Action::Controls) | Err(crate::host::menu::Action::Bind(_)) => {
                    crate::host::ui::controls::open(mtm)
                }
            }
        }
    }

    unsafe impl NSMenuItemValidation for AppDelegate {
        // Check marks, availability and the frame-rate limits' labels from the current values, as the menu opens.
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            validate(item)
        }
    }

    unsafe impl NSApplicationDelegate for AppDelegate {
        // Closing the window (the X button) quits, like any single-window app.
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window_closed(&self, _sender: &NSApplication) -> bool {
            true
        }

        // Quit via the window, Cmd-Q or the Dock: the guest has no clean shutdown path, so leave immediately rather
        // than let AppKit wait on threads that will never finish.
        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            crate::horizon::call_log::note_quit();
            println!("[+] Display: quit requested; exiting");
            std::process::exit(0);
        }
    }
);

impl AppDelegate {
    fn new(mtm: MainThreadMarker) -> objc2::rc::Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

/// Check marks, availability and the frame-rate limits' labels of a menu item (host/menu/mod.rs) from the current values.
fn validate(item: &NSMenuItem) -> bool {
    use crate::host::menu::{self, id};
    if item.action() != Some(sel!(menuCommand:)) {
        return true;
    }
    let cmd = item.tag() as u16;
    if let Some(on) = menu::checked(cmd) {
        item.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
    }
    if (id::LIMIT..id::LIMIT + 200).contains(&cmd) {
        item.setTitle(&NSString::from_str(&menu::limit_item_label((cmd - id::LIMIT) as u32)));
    }
    menu::enabled(cmd)
}

/// The game's window (its title starts with the app's name; the Controls window is the other).
fn game_window(mtm: MainThreadMarker) -> Option<objc2::rc::Retained<NSWindow>> {
    let app_name = crate::profile::app_title();
    NSApplication::sharedApplication(mtm).windows().iter().find(|w| w.title().to_string().starts_with(app_name))
}

/// A window of `height` points at the window's current shape (16:9 at first), leaving full screen first.
fn set_window_height(mtm: MainThreadMarker, height: f64) {
    let Some(w) = game_window(mtm) else { return };
    if w.styleMask().contains(NSWindowStyleMask::FullScreen) {
        w.toggleFullScreen(None);
    }
    let size = w.contentView().map_or(NSSize::new(16.0, 9.0), |v| v.bounds().size);
    let width = if size.height > 0.0 { (height * size.width / size.height).round() } else { (height * 16.0 / 9.0).round() };
    w.setContentSize(NSSize::new(width, height));
}

/// The layer presents as the Display menu says: with vsync at the display's refresh, and with low latency at most one
/// finished frame waiting for the screen (two drawables instead of three).
fn update_layer() {
    let ptr = LAYER_PTR.load(Ordering::Acquire);
    // Vulkan: MoltenVK's swapchain sets them (vulkan/window.rs makes it again when the settings change).
    if ptr == 0 || crate::settings::get().graphics.gpu == crate::settings::GpuBackend::Vulkan {
        return;
    }
    let layer = unsafe { &*(ptr as *const CAMetalLayer) };
    let vsync = crate::host::overlay::is_vsync();
    let drawables = if crate::host::overlay::is_low_latency() { 2 } else { 3 };
    if layer.displaySyncEnabled() != vsync {
        layer.setDisplaySyncEnabled(vsync);
    }
    if layer.maximumDrawableCount() != drawables {
        layer.setMaximumDrawableCount(drawables);
    }
}

/// The menu bar: the menus every desktop host shares (host/menu/mod.rs bar), each item sending menuCommand: with its id as
/// the tag. What is the Mac's own: key equivalents, Controls as a window, and "Controls…" (⌘,) atop the app menu.
fn install_menu(app: &NSApplication, mtm: MainThreadMarker) {
    use crate::host::menu::{self, id, Entry};
    let new_item = |title: &str, cmd: u16, key: &str| {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str(title),
                Some(sel!(menuCommand:)),
                &NSString::from_str(key),
            )
        };
        item.setTag(cmd as isize);
        item
    };
    let separator = |m: &NSMenu| m.addItem(&NSMenuItem::separatorItem(mtm));
    let note = |m: &NSMenu, title: &str| {
        let i = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &NSString::from_str(title), None, &NSString::from_str("")) };
        i.setEnabled(false);
        m.addItem(&i);
    };
    // A command as the Mac shows it: its key equivalent, or the key that does it shown in the title.
    let command = |m: &NSMenu, label: &str, cmd: u16| {
        let i = match cmd {
            id::QUIT => new_item(label, cmd, "q"),
            id::PERF_OVERLAY => new_item(label, cmd, "o"),
            id::FULL_SCREEN => {
                let i = new_item(label, cmd, "f");
                i.setKeyEquivalentModifierMask(objc2_app_kit::NSEventModifierFlags::Command | objc2_app_kit::NSEventModifierFlags::Control);
                i
            }
            id::CAPTURE => new_item(&format!("{label} (F9)"), cmd, ""),
            _ => new_item(label, cmd, ""),
        };
        m.addItem(&i);
    };
    // `head` fills the top of the first menu (the app menu) before its entries.
    fn fill(m: &NSMenu, entries: &[Entry], mtm: MainThreadMarker, head: Option<&dyn Fn(&NSMenu)>, leaf: &dyn Fn(&NSMenu, &Entry)) {
        for (n, e) in entries.iter().enumerate() {
            match e {
                Entry::Sub(title, inner) => {
                    let sm = NSMenu::new(mtm);
                    sm.setTitle(&NSString::from_str(title));
                    if let Some(head) = head.filter(|_| n == 0) {
                        head(&sm);
                    }
                    fill(&sm, inner, mtm, None, leaf);
                    let i = NSMenuItem::new(mtm);
                    i.setTitle(&NSString::from_str(title));
                    i.setSubmenu(Some(&sm));
                    m.addItem(&i);
                }
                other => leaf(m, other),
            }
        }
    }
    let leaf = |m: &NSMenu, e: &Entry| match e {
        Entry::Item { label, id: cmd, .. } => command(m, label, *cmd),
        Entry::Note(text) => note(m, text),
        Entry::Separator => separator(m),
        Entry::Controls => {
            command(m, "Edit Controls…", id::CONTROLS);
            command(m, "Reset Controls to Defaults", id::RESET_CONTROLS);
        }
        Entry::Sub(..) => {}
    };
    // An item AppKit handles itself (the action goes up the responder chain to NSApplication / the key window).
    let standard = |m: &NSMenu, title: &str, action: objc2::runtime::Sel, key: &str, modifiers: Option<objc2_app_kit::NSEventModifierFlags>| {
        let i = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &NSString::from_str(title), Some(action), &NSString::from_str(key))
        };
        if let Some(mask) = modifiers {
            i.setKeyEquivalentModifierMask(mask);
        }
        m.addItem(&i);
    };
    let bar = NSMenu::new(mtm);
    // The app menu as every Mac app's: About, the settings window (Controls, ⌘,), Hide / Hide Others / Show All, then Quit.
    let app_name = crate::profile::app_title();
    let head = |m: &NSMenu| {
        standard(m, &format!("About {app_name}"), sel!(orderFrontStandardAboutPanel:), "", None);
        separator(m);
        m.addItem(&new_item("Controls…", id::CONTROLS, ","));
        separator(m);
        standard(m, &format!("Hide {app_name}"), sel!(hide:), "h", None);
        standard(
            m,
            "Hide Others",
            sel!(hideOtherApplications:),
            "h",
            Some(objc2_app_kit::NSEventModifierFlags::Command | objc2_app_kit::NSEventModifierFlags::Option),
        );
        standard(m, "Show All", sel!(unhideAllApplications:), "", None);
        separator(m);
    };
    let entries = menu::bar();
    fill(&bar, &entries, mtm, Some(&head), &leaf);
    // The Window menu: Minimize (⌘M) and Zoom, before Help as on every Mac app; AppKit lists the open windows in it.
    let window_menu = NSMenu::new(mtm);
    window_menu.setTitle(&NSString::from_str("Window"));
    standard(&window_menu, "Minimize", sel!(performMiniaturize:), "m", None);
    standard(&window_menu, "Zoom", sel!(performZoom:), "", None);
    let window_item = NSMenuItem::new(mtm);
    window_item.setTitle(&NSString::from_str("Window"));
    window_item.setSubmenu(Some(&window_menu));
    let help_at = bar.numberOfItems() - 1;
    bar.insertItem_atIndex(&window_item, help_at);
    app.setWindowsMenu(Some(&window_menu));
    // The last menu is Help (menu::bar): AppKit adds its search field there.
    if let Some(help) = bar.itemAtIndex(bar.numberOfItems() - 1).and_then(|i| i.submenu()) {
        app.setHelpMenu(Some(&help));
    }
    app.setMainMenu(Some(&bar));
}

/// Create the window and run the Cocoa event loop. Must be called on the process main thread.
/// Never returns (the process exits when the window closes or the guest finishes).
pub fn run_main_thread() -> ! {
    let mtm =
        MainThreadMarker::new().expect("display::run_main_thread must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let delegate = AppDelegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    install_menu(&app, mtm);

    // The window opens at the screen shape asked for when the game can render at it.
    let shape = crate::settings::get()
        .display
        .launch_aspect
        .map(|a| a.ratio())
        .filter(|_| crate::profile::renders_screen_shape());
    let (w, h) = (shape.map_or(1280.0, |a| (720.0 * a).round()), 720.0);
    let rect = NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(w, h));
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            rect,
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    let app_name = crate::profile::app_title();
    window.setTitle(&NSString::from_str(&app_name));
    unsafe { window.setReleasedWhenClosed(false) };
    window.setBackgroundColor(Some(&objc2_app_kit::NSColor::blackColor()));
    // No separator line under the title bar: macOS draws one along the picture's top edge. NSTitlebarSeparatorStyleNone
    // = 1.
    unsafe {
        let _: () = msg_send![&window, setTitlebarSeparatorStyle: 1isize];
    }

    let device = MTLCreateSystemDefaultDevice().expect("no Metal device");
    let layer = CAMetalLayer::new();
    layer.setDevice(Some(&device));
    layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
    layer.setFramebufferOnly(true);
    layer.setDrawableSize(NSSize::new(1920.0, 1080.0));
    // Keep the game's 16:9 when the window (or full screen) has another shape: the drawable is fitted into the layer
    // (kCAGravityResizeAspect) and the black window background fills the bars.
    unsafe {
        let _: () = msg_send![&layer, setContentsGravity: &*NSString::from_str("resizeAspect")];
        // Bars (a window of another shape) are black whatever lies behind the layer.
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            static kCGColorBlack: *const std::ffi::c_void;
            fn CGColorGetConstantColor(name: *const std::ffi::c_void) -> *const std::ffi::c_void;
        }
        let black = CGColorGetConstantColor(kCGColorBlack);
        let _: () = msg_send![&layer, setBackgroundColor: black];
    }

    // The content view takes keyboard input for the game (host/ui/controls.rs).
    let view = crate::host::ui::controls::GameView::new(mtm, rect);
    view.setWantsLayer(true);
    view.setLayer(Some(&layer));
    window.setContentView(Some(&view));
    window.makeFirstResponder(Some(&view));
    // Mouse look and the game's own mouse read movement without a button down.
    window.setAcceptsMouseMovedEvents(true);
    window.makeKeyAndOrderFront(None);
    app.activate();
    crate::host::ui::controls::install(mtm, Some(&window));
    if crate::settings::get().display.editor_viewports && crate::settings::get().graphics.gpu != crate::settings::GpuBackend::Vulkan {
        crate::host::ui::viewports::install_main(mtm, &window);
    }

    // The Vulkan backend presents to the layer itself (vulkan/window.rs).
    if crate::settings::get().graphics.gpu != crate::settings::GpuBackend::Vulkan {
        crate::gpu::metal::init(device.clone(), Some(layer.clone()));
    }
    LAYER_PTR.store((&*layer) as *const CAMetalLayer as usize, Ordering::Release);
    if crate::horizon::oe::is_handheld() {
        update_handheld_drawable(true);
    }

    // Debug: --debug-close-after=N clicks the window's close button (performClose:) after N seconds, to test
    // quitting through the X button without UI scripting.
    if let Some(secs) = crate::settings::get().debug.debug_close_after {
        unsafe {
            let _: () = msg_send![&window, performSelector: sel!(performClose:), withObject: std::ptr::null::<objc2::runtime::AnyObject>(), afterDelay: secs];
        }
    }

    unsafe {
        let _: *mut objc2::runtime::AnyObject = msg_send![
            objc2::class!(NSTimer),
            scheduledTimerWithTimeInterval: 0.5f64,
            target: &*delegate,
            selector: sel!(updateTitle:),
            userInfo: std::ptr::null::<objc2::runtime::AnyObject>(),
            repeats: true
        ];
    }

    // A covered window gets no display link callbacks: the present stops waiting for one then.
    unsafe {
        let center: *mut objc2::runtime::AnyObject = msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
        let name = NSString::from_str("NSWindowDidChangeOcclusionStateNotification");
        let _: () = msg_send![center, addObserver: &*delegate, selector: sel!(occlusionChanged:), name: &*name, object: &*window];
        let name = NSString::from_str("NSWindowDidChangeBackingPropertiesNotification");
        let _: () = msg_send![center, addObserver: &*delegate, selector: sel!(backingChanged:), name: &*name, object: &*window];
    }
    set_window_scale(window.backingScaleFactor());

    WINDOW_UP.store(true, Ordering::Release);
    println!("[+] Display: window up ({w}x{h}); presenting guest frames");
    app.run();
    // Window closed / app terminated: take the whole process down (the guest has no clean shutdown path yet).
    std::process::exit(0);
}

/// The size the game presents (metal::present, at every present): the drawable takes it and kCAGravityResizeAspect fits
/// it into the window. While the workspace shows the game in its Game window, the drawable is the window itself (in points,
/// the workspace's units): its windows are laid out over the whole window and the picture is drawn into the Game
/// window's area.
/// `shape`: the aspect the picture was drawn at when the game renders at another screen shape (it still draws a 16:9
/// image, presented widened).
pub fn content_size_changed(layer: &CAMetalLayer, w: f64, h: f64, shape: Option<f64>) {
    let size = if crate::host::workspace::picture_area().is_some() {
        // In the window's pixels: the workspace draws at the display's density (its units stay points).
        let (b, s) = (layer.bounds().size, window_scale());
        NSSize::new((b.width * s).round(), (b.height * s).round())
    } else {
        NSSize::new(shape.map_or(w, |a| (h * a).round()), h)
    };
    let now = layer.drawableSize();
    if size.width >= 1.0 && size.height >= 1.0 && (now.width != size.width || now.height != size.height) {
        layer.setDrawableSize(size);
    }
}

static WINDOW_ASPECT: AtomicU64 = AtomicU64::new(0);

/// Pixels per point of the display the game window is on (f64 bits; 1 until the window is up).
static WINDOW_SCALE: AtomicU64 = AtomicU64::new(0x3ff0_0000_0000_0000);

fn set_window_scale(scale: f64) {
    if scale > 0.0 {
        WINDOW_SCALE.store(scale.to_bits(), Ordering::Relaxed);
    }
}

/// Pixels per point of the display the game window is on.
pub fn window_scale() -> f64 {
    f64::from_bits(WINDOW_SCALE.load(Ordering::Relaxed))
}

pub fn current_window_aspect() -> Option<f64> {
    let bits = WINDOW_ASPECT.load(Ordering::Relaxed);
    (bits != 0).then(|| f64::from_bits(bits))
}

/// The window's shape (width / height of the game layer), checked at every present: a game rendering at another
/// shape follows the window as it is resized. Returns whether the shape changed.
pub fn follow_window_shape(layer: &CAMetalLayer) -> bool {
    let b = layer.bounds().size;
    if b.width < 1.0 || b.height < 1.0 {
        return false;
    }
    let a = b.width / b.height;
    // A window within 1% of the picture's shape is filled (stretched by under 1%): fitted, it would leave a bar of a
    // pixel or so (a window a pixel off 16:9) showing whatever lies behind the layer.
    let d = layer.drawableSize();
    if d.height > 0.0 {
        static FILL: AtomicU64 = AtomicU64::new(2);
        let fill = ((a / (d.width / d.height)) - 1.0).abs() < 0.01;
        if FILL.swap(fill as u64, Ordering::Relaxed) != fill as u64 {
            let g = if fill { "resize" } else { "resizeAspect" };
            unsafe {
                let _: () = msg_send![layer, setContentsGravity: &*NSString::from_str(g)];
            }
        }
    }
    window_shape(a)
}

/// The window's shape, of the picture made for one in a run without (metal/ui_dump.rs) too. Returns whether the shape
/// changed.
pub fn window_shape(aspect: f64) -> bool {
    WINDOW_ASPECT.store(aspect.to_bits(), Ordering::Relaxed);
    screen_shape()
}

/// The shape the game's picture is shown at, passed on to the game: the window's, or while the workspace has focus its Game
/// window's. The workspace passes it on as soon as it lays out its windows (the game's cameras take it two presents later).
pub fn screen_shape() -> bool {
    let Some(a) = current_window_aspect() else { return false };
    let shown = crate::host::workspace::picture_area().map_or(a, |[_, _, w, h]| a * (w / h) as f64);
    crate::host::live::screen_shape(shown)
}

static LAYER_PTR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The window's CAMetalLayer (0 before the window is up or without one).
pub fn layer_ptr() -> usize {
    LAYER_PTR.load(Ordering::Acquire)
}

pub fn update_handheld_drawable(handheld: bool) {
    let ptr = LAYER_PTR.load(Ordering::Acquire);
    if ptr != 0 {
        let layer = unsafe { &*(ptr as *const CAMetalLayer) };
        let aspect = current_window_aspect().unwrap_or(16.0 / 9.0);
        let (w, h) = if handheld {
            ((720.0 * aspect).round(), 720.0)
        } else {
            ((1080.0 * aspect).round(), 1080.0)
        };
        layer.setDrawableSize(NSSize::new(w, h));
        println!("[+] Display: drawable size updated to {w}x{h} ({})", if handheld { "720p handheld" } else { "1080p docked" });
    }
}
