// agl's controls for development's cameras (agl::utl::DevTools): a sead::Controller, or a drag of the mouse, moves a
// sead::LookAtCamera. Retail games keep them.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

/// Where the game's functions are (main + offset).
pub struct Addrs {
    /// DevTools::controlCamera(float twist, camera, const Controller&, bool fly)
    pub control: usize,
    /// Moves a camera by a drag: (camera, const Vector2f& drag, float pan, float rotate, float dolly)
    pub drag: usize,
    /// How fast a controller moves and turns cameras (1 at first).
    pub speed: usize,
}

static ADDRS: OnceLock<Addrs> = OnceLock::new();

pub fn install(addrs: Addrs) {
    let _ = ADDRS.set(addrs);
}

/// Where a version of sead keeps what this writes of a sead::Controller, given by the game's profile.
pub struct Layout {
    /// The buttons held, and the left and right sticks (x, y each).
    pub buttons_held: usize,
    pub left_stick: usize,
    pub right_stick: usize,
    /// The buttons that make the camera rise, sink, go nearer to what it looks at and farther (flying: slower, faster).
    pub button_rise: u32,
    pub button_sink: u32,
    pub button_nearer: u32,
    pub button_farther: u32,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The layout given; asked for only by what the profile set up after giving it.
fn l() -> &'static Layout {
    LAYOUT.get().expect("agl_camera_control: no layout given")
}

/// The controller: what is read of it are the buttons held and the sticks.
static CONTROLLER_STATE: [AtomicU32; 0x80] = [const { AtomicU32::new(0) }; 0x80];

/// agl::utl::DevTools::CameraControlType: what the controller does to the cameras.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ControlType {
    /// Turns them about what they look at.
    Orbit = 0,
    /// Turns them where they are, and flies.
    Fly = 1,
}

/// What the controller is held at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Held {
    /// The left stick turns the cameras (x right, y up).
    pub turn: [f32; 2],
    /// The right stick moves them (x right, y ahead).
    pub go: [f32; 2],
    /// Rises (positive) or sinks.
    pub rise: f32,
    /// Farther from what they look at (positive), or nearer.
    pub away: f32,
    /// How many times as fast it moves them.
    pub speed: f32,
}

impl Default for Held {
    fn default() -> Held {
        Held { turn: [0.0; 2], go: [0.0; 2], rise: 0.0, away: 0.0, speed: 1.0 }
    }
}

/// What a drag does to the camera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drag {
    Pan,
    Rotate,
    Dolly,
}

/// What the controller does now.
static HELD_AS: AtomicU32 = AtomicU32::new(ControlType::Orbit as u32);

pub fn held_as() -> ControlType {
    if HELD_AS.load(Ordering::Relaxed) == ControlType::Fly as u32 {
        ControlType::Fly
    } else {
        ControlType::Orbit
    }
}

/// The controller, as the game takes it.
pub fn controller() -> u64 {
    CONTROLLER_STATE.as_ptr() as u64
}

/// Holds the controller as `held`. On the game's main thread.
pub fn hold(as_what: ControlType, held: Held) {
    let Some(a) = ADDRS.get() else { return };
    let set = |at: usize, v: u32| CONTROLLER_STATE[at / 4].store(v, Ordering::Relaxed);
    let pressed = |on: bool, button| if on { button } else { 0 };
    set(
        l().buttons_held,
        pressed(held.rise > 0.0, l().button_rise)
            | pressed(held.rise < 0.0, l().button_sink)
            | pressed(held.away < 0.0, l().button_nearer)
            | pressed(held.away > 0.0, l().button_farther),
    );
    let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
    crate::guest::memory::write_u32(base + a.speed as u64, held.speed.to_bits());
    // The speed is the turns' too.
    let turn = held.turn.map(|t| t / held.speed);
    for (stick, [x, y]) in [(l().left_stick, turn), (l().right_stick, held.go)] {
        set(stick, x.to_bits());
        set(stick + 4, y.to_bits());
    }
    HELD_AS.store(as_what as u32, Ordering::Relaxed);
}

/// Moves a live camera as the controller is held, for a frame. On the game's main thread.
pub fn control(camera: u64, as_what: ControlType) {
    let Some(a) = ADDRS.get() else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    // SAFETY: the game's function, and a camera the caller has found to be one.
    unsafe { crate::guest::call_with_f32s(base + a.control, &[camera, controller(), (as_what == ControlType::Fly) as u64], &[0.0]) };
}

/// Moves a live camera by a drag of (x right, y up). On the game's main thread.
pub fn drag(camera: u64, what: Drag, by: [f32; 2]) {
    let Some(a) = ADDRS.get() else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let amount = |w| if what == w { 1.0 } else { 0.0 };
    let amounts = [amount(Drag::Pan), amount(Drag::Rotate), amount(Drag::Dolly)];
    // SAFETY: as in control.
    unsafe { crate::guest::call_with_f32s(base + a.drag, &[camera, by.as_ptr() as u64], &amounts) };
}
