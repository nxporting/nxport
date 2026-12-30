// The window on Windows, through SDL3: the process main thread creates it and runs SDL's event loop, the Vulkan backend
// presents into its HWND from the thread that submits the game's frames (vulkan/window.rs), and the guest runs on its
// own threads (lib.rs), as on macOS (host/display/mac.rs).
//
// The event loop also does what AppKit and the 250 Hz controller timer do there: keys go to host/input as macOS
// virtual key codes (the bindings in controls.cfg are those codes on every host), the left mouse button is the touch
// screen, game controllers are read every 4 ms and given the game's rumble (host/rumble/sdl.rs), and the title shows
// the presented frame rate. F11 or Alt+Enter toggles full screen (borderless, at the desktop's resolution), F9 asks for a
// frame capture. Guest threads never call SDL. The window's menu bar holds the switches of the macOS app menu that apply
// here (host/menu/win.rs).
//
// Set --headless to skip the window entirely.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use sdl3::event::{Event, WindowEvent};
use sdl3::gamepad::{Axis, Button, ButtonLabel, Gamepad};
use sdl3::keyboard::{Mod, Scancode};
use sdl3::mouse::MouseButton;
use sdl3::video::FullscreenType;

use crate::host::input::{self, PadElem};
use crate::host::menu::win as menu;
use crate::host::rumble::Rumbler;

static WINDOW_UP: AtomicBool = AtomicBool::new(false);
static HWND: AtomicUsize = AtomicUsize::new(0);

/// True once the window exists (presents before that are dropped).
pub fn window_up() -> bool {
    WINDOW_UP.load(Ordering::Acquire)
}

pub fn headless() -> bool {
    crate::settings::get().display.headless
}

/// The window's HWND (0 before the window is up or without one).
pub fn hwnd() -> usize {
    HWND.load(Ordering::Acquire)
}

/// window_scale's value (as f32 bits).
static WINDOW_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// Pixels per point of the display the game window is on (the system's scale setting for it, where a window's own size is
/// in pixels): the window's size in points is its swapchain's in pixels divided by this.
pub fn window_scale() -> f64 {
    f32::from_bits(WINDOW_SCALE.load(Ordering::Relaxed)) as f64
}

fn set_window_scale(scale: f32) {
    if scale > 0.0 {
        WINDOW_SCALE.store(scale.to_bits(), Ordering::Relaxed);
    }
}

/// Docked and handheld mode only change what the game renders: the swapchain follows the window's size, not the
/// game's output resolution as the macOS drawable does.
pub fn update_handheld_drawable(_handheld: bool) {}

/// The main thread's state: the window and the open controllers.
struct Host {
    window: sdl3::video::Window,
    gamepads: sdl3::GamepadSubsystem,
    pads: Vec<(Gamepad, Rumbler)>,
    /// The size to go back to from full screen.
    windowed_size: (u32, u32),
    mouse: sdl3::mouse::MouseUtil,
    /// Mouse look holds the mouse (relative mode); F8 frees it (then it is the touch screen) and holds it again.
    mouse_held: bool,
    /// While Input > Controls waits for a binding: player 1's controller elements when it started, so only a newly
    /// pressed button or stick direction counts.
    capture_base: Option<[f32; crate::host::input::PAD_ELEM_COUNT]>,
    /// Typed text for the workspace (on while it has focus).
    text: sdl3::keyboard::TextInputUtil,
    /// While the workspace steers its view with a mouse drag (the mouse hidden, relative movement).
    steering: bool,
}

/// Create the window and run SDL's event loop. Must be called on the process main thread.
/// Never returns (the process exits when the window closes or the guest finishes).
pub fn run_main_thread() -> ! {
    let fail = |what: &str, e: &dyn std::fmt::Display| -> ! {
        eprintln!("[!!] Display: {what}: {e} (--headless runs without a window)");
        std::process::exit(1)
    };
    // Controllers keep working while another window has focus, as macOS's controller monitoring does.
    sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
    // The title's icon, which the builder writes into an app's program (icon group 1): the window and the taskbar show it.
    if has_icon_resource() {
        sdl3::hint::set("SDL_WINDOWS_INTRESOURCE_ICON", "1");
        sdl3::hint::set("SDL_WINDOWS_INTRESOURCE_ICON_SMALL", "1");
    }
    let sdl = sdl3::init().unwrap_or_else(|e| fail("SDL", &e));
    let video = sdl.video().unwrap_or_else(|e| fail("SDL video", &e));
    let gamepads = sdl.gamepad().unwrap_or_else(|e| fail("SDL game controllers", &e));
    let s = crate::settings::get();
    let (ab, xy) = crate::host::live::swaps();
    input::set_controller_swaps(ab, xy);

    // The window opens at the screen shape asked for when the game can render at it.
    let shape = s.display.launch_aspect.map(|a| a.ratio()).filter(|_| crate::profile::renders_screen_shape());
    let (w, h) = (shape.map_or(1280.0, |a| (720.0 * a).round()), 720.0);
    let base_title = crate::profile::app_title();
    let window = video
        .window(&base_title, w as u32, h as u32)
        .position_centered()
        .resizable()
        .high_pixel_density()
        .build()
        .unwrap_or_else(|e| fail("window", &e));
    let hwnd = unsafe {
        use sdl3::sys::{properties::SDL_GetPointerProperty, video};
        let props = video::SDL_GetWindowProperties(window.raw());
        SDL_GetPointerProperty(props, video::SDL_PROP_WINDOW_WIN32_HWND_POINTER, std::ptr::null_mut()) as usize
    };
    if hwnd == 0 {
        fail("window", &"no HWND");
    }
    HWND.store(hwnd, Ordering::Release);
    menu::attach(hwnd);
    // The menu bar came out of the client area: back to the size asked for.
    let mut window = window;
    let _ = window.set_size(w as u32, h as u32);
    set_window_scale(window.display_scale());
    let mut pump = sdl.event_pump().unwrap_or_else(|e| fail("SDL events", &e));
    let mut host = Host { window, gamepads, pads: Vec::new(), windowed_size: (w as u32, h as u32), mouse: sdl.mouse(), mouse_held: false, capture_base: None, text: video.text_input(), steering: false };
    if s.display.editor_viewports {
        crate::host::ui::viewports_sdl::install_main(video.clone(), &host.window);
    }
    host.hold_mouse(input::mouse_look_on());
    // Mouse look can be switched in the menu: the window takes or gives back the mouse when it is.
    let mut mouse_look = input::mouse_look_on();

    // The refresh rate is known from the first frame (vsync's limits and steps follow it).
    if let Ok(mode) = host.window.get_display().and_then(|d| d.get_mode()) {
        crate::host::live::set_refresh_rate(mode.refresh_rate);
    }
    WINDOW_UP.store(true, Ordering::Release);
    println!("[+] Display: window up ({w}x{h}); presenting guest frames");
    let start = Instant::now();
    let mut title_at = start;
    loop {
        // Events as they come, and at least every 4 ms the controllers (the 250 Hz poll macOS does).
        if let Some(e) = pump.wait_event_timeout(Duration::from_millis(4)) {
            host.event(e);
        }
        for e in pump.poll_iter() {
            host.event(e);
        }
        host.poll_controllers();
        crate::host::ui::viewports_sdl::pump(&host.window);
        if input::mouse_look_on() != mouse_look {
            mouse_look = !mouse_look;
            host.hold_mouse(mouse_look);
        }
        match menu::take_request() {
            Some(menu::Request::FullScreen) => host.toggle_fullscreen(),
            Some(menu::Request::Size(h)) => host.set_window_height(h),
            None => {}
        }
        if title_at.elapsed() >= Duration::from_millis(500) {
            title_at = Instant::now();
            host.update_title(&base_title);
            // The window can also leave full screen without being asked to (a display that goes away).
            crate::host::live::set_full_screen(host.window.fullscreen_state() != FullscreenType::Off);
            // The display's refresh rate, for the frame-rate limits vsync makes unreachable (the window may have moved).
            if let Ok(mode) = host.window.get_display().and_then(|d| d.get_mode()) {
                crate::host::live::set_refresh_rate(mode.refresh_rate);
            }
            // And its scale setting, which can also change while the window stays.
            set_window_scale(host.window.display_scale());
            if s.display.editor_viewports {
                crate::host::ui::viewports_sdl::refresh_monitors(&video);
            }
        }
        // Debug: --debug-close-after=N closes the window after N seconds, as its close button does.
        if s.debug.debug_close_after.is_some_and(|secs| start.elapsed().as_secs_f64() >= secs) {
            quit();
        }
    }
}

/// Whether this program carries an icon (group 1; the builder writes the title's into an app's program).
fn has_icon_resource() -> bool {
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut std::ffi::c_void;
        fn FindResourceW(module: *mut std::ffi::c_void, name: *const u16, kind: *const u16) -> *mut std::ffi::c_void;
    }
    const RT_GROUP_ICON: usize = 14;
    unsafe { !FindResourceW(GetModuleHandleW(std::ptr::null()), 1 as *const u16, RT_GROUP_ICON as *const u16).is_null() }
}

/// Closing the window quits: the guest has no clean shutdown path, so leave immediately.
fn quit() -> ! {
    crate::horizon::call_log::note_quit();
    println!("[+] Display: quit requested; exiting");
    std::process::exit(0)
}

impl Host {
    fn event(&mut self, e: Event) {
        // The workspace's windows outside the game window (host/ui/viewports_sdl.rs): their window events are theirs alone (the
        // close button is Dear ImGui's to answer; a window already closed may still report), the rest of their events are the
        // workspace's, as the game window's while it has focus, and nothing otherwise.
        if let Event::Window { window_id, ref win_event, .. } = e {
            if window_id != self.window.id() {
                if matches!(win_event, WindowEvent::CloseRequested) {
                    crate::host::ui::viewports_sdl::close_requested(window_id);
                }
                return;
            }
        } else if e.get_window_id().is_some_and(|id| id != self.window.id() && crate::host::ui::viewports_sdl::owns(id)) {
            let f7 = matches!(e, Event::KeyDown { scancode: Some(Scancode::F7), repeat: false, .. });
            if !f7 && !crate::host::workspace::is_active() {
                return;
            }
        }
        match e {
            Event::Quit { .. } => quit(),
            Event::Window { win_event, .. } => match win_event {
                WindowEvent::CloseRequested => quit(),
                // Key-up events go elsewhere while another window has focus: drop held keys and the mouse's touch.
                WindowEvent::FocusLost => {
                    input::clear_keys();
                    input::touch_ended(0);
                }
                WindowEvent::FocusGained if self.mouse_held => self.hold_mouse(true),
                _ => {}
            },
            // Input > Controls waits for a binding: the key sets it (Esc cancels, Delete clears), the game does not see it.
            Event::KeyDown { scancode: Some(sc), repeat, .. } if input::capturing().is_some() => {
                if !repeat {
                    input::end_capture(match sc {
                        Scancode::Escape => input::Captured::Cancel,
                        Scancode::Delete | Scancode::Backspace => input::Captured::Clear,
                        _ => match mac_key(sc) {
                            Some(code) => input::Captured::Key(code),
                            None => return,
                        },
                    });
                }
            }
            Event::MouseButtonDown { mouse_btn, .. } if input::capturing().is_some() => {
                if let Some(code) = mouse_code(mouse_btn) {
                    input::end_capture(input::Captured::Key(code));
                }
            }
            // The controller screen (host/controller_prompt.rs): Esc cancels it, the game does not see it.
            Event::KeyDown { scancode: Some(Scancode::Escape), .. } if crate::host::controller_prompt::active().is_some() => {
                crate::host::controller_prompt::cancel();
            }
            // F7: give the workspace (the editor) focus, or take it back, as on the Mac (controls_ui.rs).
            #[cfg(windows)]
            Event::KeyDown { scancode: Some(Scancode::F7), repeat, .. } => {
                if !repeat {
                    self.toggle_workspace();
                }
            }
            #[cfg(windows)]
            e if crate::host::workspace::is_active() && self.workspace_event(&e) => {}
            Event::KeyDown { scancode: Some(sc), keymod, repeat, .. } => {
                input::set_usb_key(sc.to_i32() as usize, true);
                let alt = keymod.intersects(Mod::LALTMOD | Mod::RALTMOD);
                if sc == Scancode::F11 || (sc == Scancode::Return && alt) {
                    if !repeat {
                        self.toggle_fullscreen();
                    }
                    return;
                }
                // F10: the performance overlay.
                if sc == Scancode::F10 {
                    if !repeat {
                        crate::host::overlay::toggle_overlay();
                    }
                    return;
                }
                // F8: mouse look frees the mouse, or takes it again.
                if sc == Scancode::F8 && input::mouse_look_on() {
                    if !repeat {
                        self.hold_mouse(!self.mouse_held);
                    }
                    return;
                }
                // F9, or space when no game input is bound to it (as on the Mac, controls_ui.rs): capture the frame history
                // at the next present, to show a glitch from a live session.
                let space_free = || mac_key(Scancode::Space).is_some_and(|k| !input::bindings().iter().any(|b| b.key == Some(k)));
                if crate::settings::get().dump.captures && (sc == Scancode::F9 || (sc == Scancode::Space && space_free())) {
                    if !repeat {
                        crate::gpu::history::request();
                        println!("[+] Capture requested: the frame history is written at the next present");
                    }
                    return;
                }
                if let Some(code) = mac_key(sc) {
                    input::set_key(code, true);
                }
            }
            Event::KeyUp { scancode: Some(sc), .. } => {
                input::set_usb_key(sc.to_i32() as usize, false);
                if let Some(code) = mac_key(sc) {
                    input::set_key(code, false);
                }
            }
            // Direct mouse access: the game reads the mouse itself.
            Event::MouseMotion { x, y, xrel, yrel, .. } if direct_mouse() => {
                let (sx, sy) = self.game_position(x, y);
                input::mouse_moved((sx * 1280.0) as i32, (sy * 720.0) as i32, xrel as i32, yrel as i32);
            }
            Event::MouseButtonDown { mouse_btn, .. } if direct_mouse() => mouse_button(mouse_btn, true),
            Event::MouseButtonUp { mouse_btn, .. } if direct_mouse() => mouse_button(mouse_btn, false),
            Event::MouseWheel { y, .. } if direct_mouse() => input::mouse_wheel((y * 120.0) as i32),
            // Mouse look: the held mouse moves the right stick. A freed mouse (F8) is the touch screen, as without mouse
            // look, so menus drawn for touch (a mod's, the game's) take its clicks; F8 holds it again.
            Event::MouseMotion { xrel, yrel, .. } if self.mouse_held => input::mouse_look_moved(xrel, yrel),
            // While held, the buttons are keys that controls.cfg can bind (input::MOUSE_KEYS).
            Event::MouseButtonDown { mouse_btn, .. } if self.mouse_held => mouse_key(mouse_btn, true),
            Event::MouseButtonUp { mouse_btn, .. } if self.mouse_held => mouse_key(mouse_btn, false),
            // The mouse (left button) is the touch screen: one finger at the cursor while the button is down.
            Event::MouseButtonDown { mouse_btn: MouseButton::Left, x, y, .. } => self.mouse_touch(x, y),
            Event::MouseMotion { mousestate, x, y, .. } if mousestate.left() => self.mouse_touch(x, y),
            Event::MouseButtonUp { mouse_btn: MouseButton::Left, .. } => input::touch_ended(0),
            Event::GamepadAdded { which, .. } => match self.gamepads.open(which) {
                Ok(pad) => {
                    println!("[+] Input: controller connected: {}", pad.name().unwrap_or_default());
                    // Its gyroscope and accelerometer, if it has them: motion for the game (host/input/motion.rs motion_*).
                    use sdl3::sensor::SensorType;
                    let motion = pad.sensor_set_enabled(SensorType::Gyroscope, true).is_ok()
                        && pad.sensor_set_enabled(SensorType::Accelerometer, true).is_ok();
                    if motion {
                        println!("[+] Input: the controller's motion sensors are on");
                    }
                    self.pads.push((pad, Rumbler::new()));
                }
                Err(e) => println!("[!] Input: cannot open a controller: {e}"),
            },
            // SDL's controller axes: X right, Y up out of its face, Z toward the player; acceleration in m/s^2 (the push against
            // gravity), the gyroscope in rad/s. The Switch's: X right, Y forward, Z up out of the face; acceleration in G.
            Event::GamepadSensorUpdated { which, sensor, data, timestamp } => {
                use sdl3::sensor::SensorType;
                let Some(player) = self.pads.iter().position(|(p, _)| p.id().ok() == Some(which)) else { return };
                let d = data.map(|v| v as f64);
                match sensor {
                    SensorType::Gyroscope => input::motion_gyro(player, [d[0], -d[2], d[1]], timestamp),
                    SensorType::Accelerometer => {
                        const G: f64 = 9.80665;
                        input::motion_accel(player, [-d[0] / G, d[2] / G, -d[1] / G]);
                    }
                    _ => {}
                }
            }
            Event::GamepadRemoved { which, .. } => {
                if let Some(i) = self.pads.iter().position(|(p, _)| p.id().ok() == Some(which)) {
                    input::motion_clear(i);
                }
                self.pads.retain(|(p, _)| p.id().ok() != Some(which));
                println!("[+] Input: controller disconnected");
            }
            _ => {}
        }
    }

    fn toggle_fullscreen(&mut self) {
        let full = self.window.fullscreen_state() != FullscreenType::Off;
        if !full {
            self.windowed_size = self.window.size();
        }
        // No menu bar in full screen.
        menu::show(hwnd(), full);
        match self.window.set_fullscreen(!full) {
            // Adaptive presentation (variable refresh) applies in full screen (live::present_mode).
            Ok(()) => crate::host::live::set_full_screen(!full),
            Err(e) => {
                println!("[!] Display: full screen: {e}");
                menu::show(hwnd(), !full);
            }
        }
        // SDL's restored size does not allow for the menu bar coming back.
        if full {
            let (w, h) = self.windowed_size;
            let _ = self.window.set_size(w, h);
        }
    }

    /// A windowed window of `height` points at the window's current shape (16:9 at first), leaving full screen first.
    fn set_window_height(&mut self, height: u32) {
        if self.window.fullscreen_state() != FullscreenType::Off {
            self.toggle_fullscreen();
        }
        let (w, h) = self.window.size();
        let width = if h > 0 { (height as u64 * w as u64 / h as u64) as u32 } else { height * 16 / 9 };
        let _ = self.window.set_size(width, height);
    }

    /// Mouse look: hold the mouse in the window (hidden, relative movement) or free it.
    fn hold_mouse(&mut self, hold: bool) {
        self.mouse.set_relative_mouse_mode(&self.window, hold);
        self.mouse_held = hold;
    }

    /// Gives the workspace focus or takes it back (F7). With focus the mouse is free and typed text goes to it; held game
    /// keys are dropped so none is stuck across the handover.
    #[cfg(windows)]
    fn toggle_workspace(&mut self) {
        let on = crate::host::workspace::toggle();
        // A click that brings one of the workspace's windows to the front is also a click in it (SDL drops it otherwise); one
        // that brings the game to the front stays out of the game.
        sdl3::hint::set("SDL_MOUSE_FOCUS_CLICKTHROUGH", if on { "1" } else { "0" });
        input::clear_keys();
        if on {
            self.hold_mouse(false);
            self.text.start(&self.window);
        } else {
            self.steer(false);
            self.text.stop(&self.window);
        }
    }

    /// A mouse position of the workspace: a fraction of the game window, or with viewports a point on the desktop, whichever
    /// of the workspace's windows it is in.
    #[cfg(windows)]
    fn mouse_at(&self, window_id: u32, x: f32, y: f32) -> crate::host::workspace::InputEvent {
        use crate::host::workspace::InputEvent;
        if !crate::host::workspace::viewports::active() {
            let (w, h) = self.window.size();
            return InputEvent::MousePos(x / w.max(1) as f32, y / h.max(1) as f32);
        }
        let (ox, oy) = if window_id == self.window.id() { self.window.position() } else { crate::host::ui::viewports_sdl::position_px(window_id).unwrap_or((0, 0)) };
        let k = window_scale() as f32;
        InputEvent::MouseScreen((ox as f32 + x) / k, (oy as f32 + y) / k)
    }

    /// While the workspace steers its view: the mouse hidden and moving relatively, its movement steering.
    #[cfg(windows)]
    fn steer(&mut self, on: bool) {
        if on != self.steering {
            self.mouse.set_relative_mouse_mode(&self.window, on);
            self.steering = on;
        }
    }

    /// An event for the workspace while it has focus (host/workspace: macOS key codes, positions as fractions of the
    /// window); false for one it leaves to the window (full screen, the performance overlay, controllers, quitting).
    #[cfg(windows)]
    fn workspace_event(&mut self, e: &Event) -> bool {
        use crate::host::workspace::{push_input, steers, InputEvent};
        let (w, h) = self.window.size();
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let mods = |m: Mod| InputEvent::Mods {
            shift: m.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD),
            ctrl: m.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD),
            alt: m.intersects(Mod::LALTMOD | Mod::RALTMOD),
            sup: m.intersects(Mod::LGUIMOD | Mod::RGUIMOD),
        };
        match *e {
            Event::KeyDown { scancode: Some(sc), .. } if matches!(sc, Scancode::F10 | Scancode::F11) => false,
            Event::KeyDown { scancode: Some(Scancode::Return), keymod, .. } if keymod.intersects(Mod::LALTMOD | Mod::RALTMOD) => false,
            // F9 captures in the workspace too (space is the workspace's there).
            Event::KeyDown { scancode: Some(Scancode::F9), repeat, .. } if crate::settings::get().dump.captures => {
                if !repeat {
                    crate::gpu::history::request();
                    println!("[+] Capture requested: the frame history is written at the next present");
                }
                true
            }
            Event::KeyDown { scancode: Some(sc), keymod, .. } | Event::KeyUp { scancode: Some(sc), keymod, .. } => {
                push_input(mods(keymod));
                if let Some(code) = mac_key(sc) {
                    push_input(InputEvent::Key(code, matches!(e, Event::KeyDown { .. })));
                }
                true
            }
            Event::TextInput { ref text, .. } => {
                text.chars().filter(|c| !c.is_control()).for_each(|c| push_input(InputEvent::Char(c as u32)));
                true
            }
            Event::MouseMotion { window_id, x, y, xrel, yrel, .. } => {
                push_input(if self.steering { InputEvent::MouseSteer(xrel / w, yrel / h) } else { self.mouse_at(window_id, x, y) });
                true
            }
            Event::MouseButtonDown { window_id, mouse_btn, x, y, .. } | Event::MouseButtonUp { window_id, mouse_btn, x, y, .. } => {
                let down = matches!(e, Event::MouseButtonDown { .. });
                let b = match mouse_btn {
                    MouseButton::Left => 0u8,
                    MouseButton::Right => 1,
                    _ => 2,
                };
                if !self.steering {
                    push_input(self.mouse_at(window_id, x, y));
                }
                push_input(InputEvent::MouseButton(b, down));
                // The left button steers with Alt only (Option on the Mac).
                let alt = Mod::from_bits_truncate(unsafe { sdl3::sys::keyboard::SDL_GetModState() }.0).intersects(Mod::LALTMOD | Mod::RALTMOD);
                self.steer(down && steers() && (b != 0 || alt));
                true
            }
            Event::MouseWheel { x, y, .. } => {
                // Dear ImGui's horizontal sense is SDL's reversed (as host/ui/sdl.rs).
                push_input(InputEvent::MouseWheel(-x, y));
                true
            }
            _ => false,
        }
    }

    fn mouse_touch(&self, x: f32, y: f32) {
        let (nx, ny) = self.game_position(x, y);
        input::touch_moved(0, nx, ny);
    }

    /// A window position in the game's picture, 0 to 1 across each side (outside the picture when it is letterboxed): the
    /// picture is fitted into the window at the shape it renders at (16:9 letterboxed, or the window's own with the
    /// dynamic aspect ratio: vulkan/window.rs); window coordinates, y grows downwards.
    fn game_position(&self, x: f32, y: f32) -> (f64, f64) {
        let (bw, bh) = self.window.size();
        let (bw, bh) = (bw as f64, bh as f64);
        if bw <= 0.0 || bh <= 0.0 {
            return (0.0, 0.0);
        }
        let a = crate::profile::rendered_aspect().unwrap_or(16.0 / 9.0);
        let (w, h) = if bw > bh * a { (bh * a, bh) } else { (bw, bw / a) };
        let (x0, y0) = ((bw - w) / 2.0, (bh - h) / 2.0);
        ((x as f64 - x0) / w, (y as f64 - y0) / h)
    }

    /// Reads every open controller into host/input's controller elements, in the order they were connected: the first
    /// is player 1 (with the keyboard), the next player 2 and so on. Sends each the game's rumble.
    fn poll_controllers(&mut self) {
        use PadElem as P;
        let mut players: Vec<[f32; crate::host::input::PAD_ELEM_COUNT]> = Vec::with_capacity(self.pads.len());
        for (pad, rumble) in self.pads.iter_mut().take(input::MAX_PLAYERS) {
            let mut v = [0f32; crate::host::input::PAD_ELEM_COUNT];
            let mut put = |e: PadElem, val: f32| v[e.index()] = v[e.index()].max(val);
            let button = |b: Button| if pad.button(b) { 1.0 } else { 0.0 };
            // SDL names the face buttons by position; macOS reads them by label (input::face_elems). Each position's
            // label (Xbox letters where SDL does not know the controller) picks its element.
            let faces = input::face_elems(true);
            for (b, xbox) in [(Button::South, 0), (Button::East, 1), (Button::West, 2), (Button::North, 3)] {
                let label = match pad.button_label_for_gamepad_type(b) {
                    ButtonLabel::A | ButtonLabel::Cross => 0,
                    ButtonLabel::B | ButtonLabel::Circle => 1,
                    ButtonLabel::X | ButtonLabel::Square => 2,
                    ButtonLabel::Y | ButtonLabel::Triangle => 3,
                    ButtonLabel::Unknown => xbox,
                };
                put(faces[label], button(b));
            }
            put(P::LeftShoulder, button(Button::LeftShoulder));
            put(P::RightShoulder, button(Button::RightShoulder));
            put(P::Menu, button(Button::Start));
            put(P::Options, button(Button::Back));
            put(P::Home, button(Button::Guide));
            put(P::LeftStickButton, button(Button::LeftStick));
            put(P::RightStickButton, button(Button::RightStick));
            put(P::DpadUp, button(Button::DPadUp));
            put(P::DpadDown, button(Button::DPadDown));
            put(P::DpadLeft, button(Button::DPadLeft));
            put(P::DpadRight, button(Button::DPadRight));
            let axis = |a: Axis| (pad.axis(a) as f32 / 32767.0).clamp(-1.0, 1.0);
            put(P::LeftTrigger, axis(Axis::TriggerLeft).max(0.0));
            put(P::RightTrigger, axis(Axis::TriggerRight).max(0.0));
            // SDL's y axes grow downwards.
            for (elems, x, y) in [
                ([P::LeftStickUp, P::LeftStickDown, P::LeftStickLeft, P::LeftStickRight], Axis::LeftX, Axis::LeftY),
                ([P::RightStickUp, P::RightStickDown, P::RightStickLeft, P::RightStickRight], Axis::RightX, Axis::RightY),
            ] {
                let (x, y) = dead_zone(axis(x), -axis(y));
                for (e, val) in elems.into_iter().zip([y.max(0.0), (-y).max(0.0), (-x).max(0.0), x.max(0.0)]) {
                    put(e, val);
                }
            }
            rumble.update(pad);
            players.push(v);
        }
        // Input > Controls waits for a binding: player 1's first newly pressed button or stick direction sets it.
        match (input::capturing(), players.first()) {
            (Some(_), Some(v)) => match self.capture_base {
                None => self.capture_base = Some(*v),
                Some(base) => {
                    if let Some(i) = (0..v.len()).find(|&i| v[i] > 0.6 && base[i] < 0.3) {
                        input::end_capture(input::Captured::Pad(input::PAD_ELEMS[i]));
                        self.capture_base = None;
                    }
                }
            },
            _ => self.capture_base = None,
        }
        input::set_players(&players);
    }

    fn update_title(&mut self, base_title: &str) {
        let fps = crate::gpu::vulkan::display_fps();
        let title = if let Some(s) = input::capturing() {
            format!("{base_title}  |  Press a key or controller button for {} (Esc cancels, Delete clears)", s.label())
        } else if fps > 0.0 && menu::fps_in_title() {
            format!("{base_title}  |  {:.0} fps", fps)
        } else {
            base_title.to_string()
        };
        if self.window.title() != title {
            let _ = self.window.set_title(&title);
        }
        static LOGGED: AtomicBool = AtomicBool::new(false);
        if fps > 0.0 && !LOGGED.swap(true, Ordering::Relaxed) {
            println!("[+] Display: window title now \"{}\"", title);
        }
    }
}

/// SDL reports the sticks' raw positions, which rest a few percent off centre; GameController removes that before
/// macOS sees the values. A radial dead zone does the same here, rescaled so the stick still reaches 1 at its edge.
fn dead_zone(x: f32, y: f32) -> (f32, f32) {
    const DEAD: f32 = 0.12;
    let m = (x * x + y * y).sqrt();
    if m <= DEAD {
        return (0.0, 0.0);
    }
    let k = ((m - DEAD) / (1.0 - DEAD)).min(1.0) / m;
    (x * k, y * k)
}

fn direct_mouse() -> bool {
    crate::settings::get().input.direct_mouse
}

/// The key code of a mouse button, as a bindable key (input::MOUSE_KEYS).
fn mouse_code(button: MouseButton) -> Option<u16> {
    let i = match button {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        MouseButton::X2 => 3,
        MouseButton::X1 => 4,
        _ => return None,
    };
    Some(input::MOUSE_KEYS[i].0)
}

fn mouse_key(button: MouseButton, down: bool) {
    if let Some(code) = mouse_code(button) {
        input::set_key(code, down);
    }
}

fn mouse_button(button: MouseButton, down: bool) {
    let bit = match button {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        MouseButton::X2 => 3,
        MouseButton::X1 => 4,
        _ => return,
    };
    input::mouse_button(bit, down);
}

/// The macOS virtual key code (what controls.cfg stores) of the key at SDL scancode `sc` (USB HID usage).
fn mac_key(sc: Scancode) -> Option<u16> {
    input::mac_key_of_usage(sc.to_i32())
}
