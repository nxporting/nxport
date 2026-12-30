// The camera the editor flies: the one each game's own editor used (TotK: the terrain module's editor camera; Splatoon
// 3: its camera module's main camera under an editor controller), given by the game's profile.

use crate::profile::engines::modulesystem::editor::objects::View;
use crate::profile::libs::agl::utl::dev_tools::Drag;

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
