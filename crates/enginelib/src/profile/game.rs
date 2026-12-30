// What nxport does differently in one game: its profile answers here (Game), the engine asks the running game's.

use super::{active, engines::unity, libs};

/// One of the title's development switches: what the game's own debug features turn on and off.
pub struct Switch {
    pub label: &'static str,
    pub get: fn() -> bool,
    pub set: fn(bool),
    /// What edit mode sets it to.
    pub editing: bool,
    /// Keeps the user's choice for the next start (the menu calls it; edit mode's changes are not kept).
    pub remember: Option<fn(bool)>,
}

/// A title's own option in the Game menu.
pub enum MenuOption {
    VariableFrameRate,
    DynamicAspectRatio,
    ExactMouseAim,
    FieldOfView,
    /// In percent of the game's own: what it is, and setting it (kept for the next start).
    DrawDistance { percent: fn() -> u32, set: fn(u32) },
}

/// What a game's profile answers, where it is not what most games do.
pub trait Game: Sync + std::fmt::Debug {
    /// Whether the game's time follows real time (a profile patch), so it may run at any frame rate.
    fn real_time(&self) -> bool {
        unity::real_time()
    }

    /// Whether the game stretches its time step to the frames it shows (its own pacer scales the step by the present
    /// interval): only then may frames be held longer than the frame-rate limit asks for evenness; any other game would
    /// run slower.
    fn stretches_step(&self) -> bool {
        false
    }

    /// The title's development switches (the menu bar's Debug menu; edit mode sets them too).
    fn debug_switches(&self) -> &'static [Switch] {
        &[]
    }

    /// The scenes the title can be sent to from the Debug menu (versus stages to walk).
    fn debug_scenes(&self) -> &'static [&'static str] {
        &[]
    }

    /// Sends the title to `scene` (one of debug_scenes) if it can go there now. On the game's thread.
    fn walk_stage(&self, _scene: &'static str) -> bool {
        false
    }

    /// The aspect the game renders at when a profile patch changed it from the game's own (the screen shape asked for).
    fn rendered_aspect(&self) -> Option<f64> {
        None
    }

    /// Called once at each present: the aspect the picture being presented was drawn at (rendered_aspect, where the
    /// profile does not know how far the game's drawing runs behind).
    fn presented_aspect(&self) -> Option<f64> {
        self.rendered_aspect()
    }

    /// Whether the game will render at the screen's shape (known before its code is patched: the window opens at that
    /// shape).
    fn renders_screen_shape(&self) -> bool {
        false
    }

    /// The screen's shape changed (the window was resized): a game rendering at another shape follows it.
    fn screen_aspect_changed(&self, _aspect: f64) {}

    /// Whether the profile knows how to read the scene size, so Graphics > Rendering Resolution applies to the game.
    fn reports_scene_size(&self) -> bool {
        false
    }

    /// The size the game renders its 3D scene at (resolution scaling's size classes). None: not known yet, so nothing
    /// scales.
    fn scene_size(&self) -> Option<(u32, u32)> {
        None
    }

    /// A texture was initialized with the guest frame pointer `fp` (games that read their scene size from where its
    /// targets are made).
    ///
    /// # Safety
    /// `fp` is the guest's frame pointer at the initialization.
    unsafe fn texture_initialized(&self, _width: u32, _height: u32, _fp: usize) {}

    /// Its own settings sections (the options its profile defines).
    #[cfg(any(target_os = "macos", windows))]
    fn option_sections<'a>(&self, _s: &'a mut crate::settings::Settings) -> Vec<(&'static str, &'a mut dyn crate::settings::edit::Section)> {
        Vec::new()
    }

    /// Its own options in the Game menu.
    fn menu_options(&self) -> Vec<MenuOption> {
        Vec::new()
    }
}

/// A game the engine needs to do nothing differently in.
#[derive(Debug)]
pub struct Other;

impl Game for Other {}

pub fn real_time() -> bool {
    active().game.real_time()
}

pub fn stretches_game_step() -> bool {
    active().game.stretches_step()
}

pub fn debug_switches() -> &'static [Switch] {
    active().game.debug_switches()
}

pub fn debug_scenes() -> &'static [&'static str] {
    active().game.debug_scenes()
}

/// Sends the title to scene `name` if it is one of debug_scenes and the game can go there now. On the game's thread.
pub fn walk_stage(name: &str) -> bool {
    debug_scenes().iter().find(|s| **s == name).is_some_and(|s| active().game.walk_stage(s))
}

/// Sends the title to scene `name` (one of debug_scenes), on the game's thread.
#[cfg(nx_runtime)]
pub fn load_debug_scene(name: &'static str) {
    super::game_thread::post(move || {
        if !walk_stage(name) {
            println!("[!] Scene: {name} not loaded (a scene change is under way, or the game is not ready)");
        }
    });
}

/// Whether the game is drawn from agl's debug camera; None where the game has none.
pub fn debug_camera() -> Option<bool> {
    #[cfg(nx_runtime)]
    return libs::agl::layer::renderer::Renderer::instance().and_then(|r| r.debug_camera_state());
    #[cfg(not(nx_runtime))]
    None
}

/// Draws the game from agl's debug camera, or no more (between two frames, on the game's main thread).
pub fn set_debug_camera(on: bool) {
    #[cfg(nx_runtime)]
    super::game_thread::post_between_frames(move || {
        if let Some(r) = libs::agl::layer::renderer::Renderer::instance() {
            r.set_debug_camera_state(on);
        }
    });
    #[cfg(not(nx_runtime))]
    let _ = on;
}

pub fn rendered_aspect() -> Option<f64> {
    active().game.rendered_aspect()
}

pub fn presented_aspect() -> Option<f64> {
    active().game.presented_aspect()
}

/// The shape the game starts rendering at, where it is to follow the screen's (the dynamic aspect ratio setting); None: it
/// keeps its own.
#[cfg(nx_runtime)]
pub fn starting_aspect() -> Option<f64> {
    let settings = crate::settings::get();
    if !settings.totk.enhancements.dynamic_aspect_ratio {
        println!("[+] Aspect: hooks installed; the game keeps its 16:9 shape (the dynamic aspect ratio setting is off)");
        return None;
    }
    let launch = settings.display.launch_aspect;
    match launch {
        Some(a) => println!("[+] Aspect: the game renders at the screen's shape, starting at {a}"),
        None => println!("[+] Aspect: the game renders at the screen's shape"),
    }
    Some(launch.map_or(16.0 / 9.0, |a| a.ratio()))
}

pub fn renders_screen_shape() -> bool {
    active().game.renders_screen_shape()
}

pub fn screen_aspect_changed(aspect: f64) {
    active().game.screen_aspect_changed(aspect)
}

pub fn reports_scene_size() -> bool {
    active().game.reports_scene_size()
}

pub fn scene_size() -> Option<(u32, u32)> {
    active().game.scene_size()
}

/// # Safety
/// As `Game::texture_initialized`.
pub unsafe fn texture_initialized(width: u32, height: u32, fp: usize) {
    active().game.texture_initialized(width, height, fp)
}

pub fn options() -> Vec<MenuOption> {
    active().game.menu_options()
}
