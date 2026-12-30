// The camera the editor flies: the one each game's own editor used (TotK: the terrain module's editor camera; Splatoon
// 3: its camera module's main camera under an editor controller), given by the game's profile.

use crate::profile::libs::sead::gfx::camera::View;
use crate::profile::game_thread::post_between_frames;
use crate::profile::libs::agl::layer::renderer::Renderer;
use crate::profile::libs::agl::utility::dev_tools::{ControlType, DevTools, Drag, Held};

pub struct Camera {
    /// Whether it has the view; None where it cannot be had now.
    pub state: fn() -> Option<bool>,
    /// Takes the view from where the game's camera is, or gives it back. On the game's main thread.
    pub set: fn(bool),
    /// Moves it by a drag of (x right, y up). On the game's main thread.
    pub drag: fn(Drag, [f32; 2]),
    /// How the view is seen, as of the last frame.
    pub view: fn() -> Option<View>,
    /// The view's near and far planes (metres). On the game's thread.
    pub depth_range: fn() -> Option<(f32, f32)>,
    /// Where the view is seen from. On the game's thread.
    pub eye: fn() -> Option<[f32; 3]>,
}

pub static CAMERA: crate::profile::given::Given<Camera> = crate::profile::given::Given::new();

/// How many times as fast it flies in a hurry.
const FAST: f32 = 4.0;

/// What flies the free camera.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Flight {
    /// Turns it (x right, y up): at 1, as a stick held all the way would.
    pub turn: [f32; 2],
    /// Moves it (x right, y ahead).
    pub go: [f32; 2],
    /// Moves it up, or down.
    pub rise: f32,
    /// Farther from what it looks at, or nearer; the farther, the faster the game moves it.
    pub away: f32,
    /// It turns about what it looks at, not where it is.
    pub orbit: bool,
    /// How many times as fast it goes.
    pub speed: f32,
    /// Several times as fast meanwhile.
    pub fast: bool,
}

/// Whether the free camera has the view: the game's editor camera; where it has none, agl's layer debug cameras. None where
/// there is neither now.
pub fn free() -> Option<bool> {
    CAMERA.get().and_then(|c| (c.state)()).or_else(|| Renderer::instance()?.debug_camera_state())
}

pub fn set_free(on: bool) {
    post_between_frames(move || match CAMERA.get().filter(|c| (c.state)().is_some()) {
        Some(c) => (c.set)(on),
        None => {
            if let Some(r) = Renderer::instance() {
                r.set_debug_camera_state(on);
            }
        }
    });
}

/// Flies the free camera so from now on, or no more.
pub fn fly(flight: Option<Flight>) {
    post_between_frames(move || match flight {
        Some(Flight { turn, go, rise, away, orbit, speed, fast }) => {
            let speed = if fast { speed * FAST } else { speed };
            DevTools::hold(if orbit { ControlType::Orbit } else { ControlType::Fly }, Held { turn, go, rise, away, speed })
        }
        None => DevTools::hold(ControlType::Orbit, Held::default()),
    });
}

/// Moves the free camera by a drag of (x right, y up).
pub fn drag(what: Drag, by: [f32; 2]) {
    // The debug camera is seen from before the free camera.
    post_between_frames(move || match Renderer::instance().filter(|r| r.debug_camera_state() == Some(true)) {
        Some(r) => r.drag_debug_cameras(what, by),
        None => {
            if let Some(c) = CAMERA.get() {
                (c.drag)(what, by);
            }
        }
    });
}
