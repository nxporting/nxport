// The workspace: while it has focus (F7 on macOS) the game's window becomes a docking workspace on the overlay's Dear ImGui
// context, with the game's picture in a window of its own and around it the windows and menus a profile registers (its
// tools), in tabs of a layout each. It receives the keyboard and mouse instead of the game: the game view queues input events on the main thread
// (push_input), the overlay drains them into Dear ImGui and draws the workspace on the Presentation Thread (ui.rs).

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod docking;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub mod ui;

pub mod images;
#[cfg(any(target_os = "macos", windows))]
pub mod viewports;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// Where a window goes in the default layout, around the game's picture.
#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Left,
    Right,
    Bottom,
}

/// The game's window in the workspace as of the last frame: its area (pixels: x, y, width, height) and whether the mouse
/// is over it.
#[derive(Clone, Copy, Default)]
pub struct Game {
    pub area: [f32; 4],
    pub hovered: bool,
    /// A drag of the tools' own (a payload named `DRAG_PAYLOAD`) is over the window, and whether it was let go there.
    pub drag_over: bool,
    pub dropped: bool,
}

/// The name of the payload a tool's drag carries to the Game window (the tool keeps what it drags).
pub const DRAG_PAYLOAD: &str = "nx_tool_drag";

/// One window of a profile's tools: its id and title, where it goes in a tab that does not say, and its drawing.
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub struct Window {
    pub id: &'static str,
    pub title: &'static str,
    pub side: Side,
    pub draw: fn(&dear_imgui_rs::Ui, &Game),
}

/// A tab: the windows laid out for one kind of work, each where it goes and whether it is open at first. Any other window can
/// be opened in it too. The sides' sizes are parts of the workspace.
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub struct Tab {
    pub id: &'static str,
    pub title: &'static str,
    pub windows: &'static [(&'static str, Side, bool)],
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
}

/// A profile's tools: its windows, the tabs, its menus (drawn in the menu bar before View), what it adds to View, what it shows at the
/// end of the menu bar, the row of tools over the game's picture, what it does each frame before the windows, and what it does when the workspace gets or loses focus.
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub struct Tools {
    pub windows: &'static [Window],
    pub tabs: &'static [Tab],
    pub menus: fn(&dear_imgui_rs::Ui),
    pub view: fn(&dear_imgui_rs::Ui),
    pub status: fn(&dear_imgui_rs::Ui),
    pub toolbar: fn(&dear_imgui_rs::Ui),
    pub frame: fn(&dear_imgui_rs::Ui, &Game),
    pub focus: fn(bool),
    /// Whether the running game has what a window (by id) is about. One it has not is left out, and with it a tab it is the
    /// first of.
    pub has: fn(&str) -> bool,
}

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
static TOOLS: OnceLock<&'static Tools> = OnceLock::new();

/// The running game's profile puts its tools in the workspace (once).
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub fn register(tools: &'static Tools) {
    let _ = TOOLS.set(tools);
}

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
fn tools() -> Option<&'static Tools> {
    TOOLS.get().copied()
}

/// Windows to open at the next frame, by id, and whether they come forward.
static TO_SHOW: Mutex<Vec<(&'static str, bool)>> = Mutex::new(Vec::new());

/// Opens a tools' window (by its id) in the tab shown at the next frame; one already open stays where it is, behind another
/// window too.
pub fn open(id: &'static str) {
    if let Ok(mut s) = TO_SHOW.lock() {
        s.push((id, false));
    }
}

/// Opens a tools' window (by its id) at the next frame and brings it in front of the windows beside it: in the tab shown if it
/// is open there or the tab is laid out with it, else in the first tab that is.
pub fn show(id: &'static str) {
    if let Ok(mut s) = TO_SHOW.lock() {
        s.push((id, true));
    }
}

/// Whether the workspace has focus.
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Gives the workspace focus, or takes it away; returns the new state. The caller (the game view) drops any held game keys
/// so the game does not see one stuck across the handover.
pub fn toggle() -> bool {
    let next = !is_active();
    ACTIVE.store(next, Ordering::Relaxed);
    drain_input();
    if next {
        // What was held when the workspace last had focus, it did not see let go.
        (0..128).for_each(|code| push_input(InputEvent::Key(code, false)));
        (0..3).for_each(|button| push_input(InputEvent::MouseButton(button, false)));
        push_input(InputEvent::Mods { shift: false, ctrl: false, alt: false, sup: false });
    } else {
        set_picture_area(None);
    }
    #[cfg(any(target_os = "macos", target_os = "ios", windows))]
    if let Some(t) = tools() {
        (t.focus)(next);
    }
    next
}

/// Where the game's picture is shown while the workspace has focus: its window, as fractions of the window (x, y, width,
/// height from the top left). The game renders at that area's shape and is presented into it.
static PICTURE_AREA: Mutex<Option<[f32; 4]>> = Mutex::new(None);

/// The game picture's area while the workspace has focus; None for the whole window.
pub fn picture_area() -> Option<[f32; 4]> {
    if !is_active() {
        return None;
    }
    *PICTURE_AREA.lock().ok()?
}

pub(crate) fn set_picture_area(area: Option<[f32; 4]>) {
    if let Ok(mut a) = PICTURE_AREA.lock() {
        *a = area.filter(|a| a[2] > 0.0 && a[3] > 0.0);
    }
}

/// How much of a picture of shape `picture` an area of shape `area` shows when the picture covers it (width and height,
/// as shares of the picture's): its middle, as much as fits. A game that renders at the area's shape covers it (it
/// draws at the shape the area had a frame before); with the arguments swapped it is the share of the area a picture
/// fitted into it takes, the bars around a game that cannot follow (metal/present.rs).
/// Where in the Game window's area the picture was last drawn, as fractions of the area (x, y, width, height): the
/// whole area for a game that renders at its shape, else the part inside the bars.
static PICTURE_FIT: Mutex<[f32; 4]> = Mutex::new([0.0, 0.0, 1.0, 1.0]);

/// The presenter's report of where in the area it drew the picture.
pub fn set_picture_fit(fit: [f32; 4]) {
    if let Ok(mut f) = PICTURE_FIT.lock() {
        *f = fit;
    }
}

/// The part of `area` (x, y, width, height) the picture is drawn in.
pub fn picture_rect([x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let [fx, fy, fw, fh] = PICTURE_FIT.lock().map(|f| *f).unwrap_or([0.0, 0.0, 1.0, 1.0]);
    [x + w * fx, y + h * fy, w * fw, h * fh]
}

pub fn cover(area: f32, picture: f32) -> [f32; 2] {
    if area > picture {
        [1.0, picture / area]
    } else {
        [area / picture, 1.0]
    }
}

/// Whether a drag of the mouse from where it is now steers what the game's picture shows: the game view then hides the
/// cursor and keeps it where it is.
static STEERS: AtomicBool = AtomicBool::new(false);

pub fn steers() -> bool {
    STEERS.load(Ordering::Relaxed) || CANVAS_STEERS.load(Ordering::Relaxed)
}

/// A node canvas (the node editor pans with the mouse) asks for the same: while it is hovered, or its pan is held, the
/// cursor is hidden and kept, and the steering moves the mouse Dear ImGui sees instead (a virtual position), so the canvas
/// pans as if the mouse moved. Asked each frame; takes effect at the next one.
static CANVAS_ASK: AtomicBool = AtomicBool::new(false);
static CANVAS_STEERS: AtomicBool = AtomicBool::new(false);

pub fn canvas_steers() -> bool {
    CANVAS_STEERS.load(Ordering::Relaxed)
}

pub fn ask_canvas_steers() {
    CANVAS_ASK.store(true, Ordering::Relaxed);
}

pub fn set_steers(on: bool) {
    STEERS.store(on, Ordering::Relaxed);
}

/// How far the mouse has steered since it was last asked (pixels), and takes it.
static STEERED: Mutex<[f32; 2]> = Mutex::new([0.0; 2]);

pub fn take_steered() -> [f32; 2] {
    STEERED.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default()
}

/// An input event, in platform-neutral terms, queued by the game view for the workspace's Dear ImGui context.
#[derive(Clone, Copy)]
pub enum InputEvent {
    /// Mouse position as a fraction (0..1) of the window's picture, top-left origin (the overlay scales it by the Dear
    /// ImGui display size).
    MousePos(f32, f32),
    /// Button 0 = left, 1 = right, 2 = middle/other; down or up.
    MouseButton(u8, bool),
    /// Mouse movement while it steers (hidden, where it was), as fractions of the window's picture.
    MouseSteer(f32, f32),
    /// Mouse position in the host's screen coordinates (points, platform space), while viewports are on.
    MouseScreen(f32, f32),
    /// Wheel delta in lines (x, y).
    MouseWheel(f32, f32),
    /// A key by its macOS virtual key code; down or up.
    Key(u16, bool),
    /// A typed character (a Unicode scalar value).
    Char(u32),
    /// The modifier keys' current state.
    Mods { shift: bool, ctrl: bool, alt: bool, sup: bool },
}

static INPUT: Mutex<Vec<InputEvent>> = Mutex::new(Vec::new());

/// Queue an input event for the workspace (on the main thread while it has focus).
pub fn push_input(ev: InputEvent) {
    if let Ok(mut q) = INPUT.lock() {
        // Bounded, in case the overlay is not draining (headless, or a stalled present).
        if q.len() < 8192 {
            q.push(ev);
        }
    }
}

/// Take the queued events (on the Presentation Thread before building the Dear ImGui frame).
pub(crate) fn drain_input() -> Vec<InputEvent> {
    INPUT.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::cover;

    #[test]
    fn a_picture_covers_its_area() {
        assert_eq!(cover(2.0, 1.0), [1.0, 0.5]);
        assert_eq!(cover(0.5, 1.0), [0.5, 1.0]);
        assert_eq!(cover(1.0, 1.0), [1.0, 1.0]);
    }
}
