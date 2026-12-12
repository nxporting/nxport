// The in-engine editor: the running game becomes an editor, its windows drawn on the overlay's Dear ImGui context
// (host/overlay.rs). Here: whether it has focus, its input queue, the game operations it uses (backend.rs, implemented by
// each game's profile), the map documents it edits and the mod it saves them into (output.rs); its windows are `ui`.
//
// Focus: the editor is off until toggled (F7 on macOS). While it has focus its panels are shown and it receives the
// keyboard and mouse instead of the game (host/controls_ui.rs routes input here and suppresses the game's).
//
// Threading: the game view queues input events on the main thread (push_input); the overlay drains them into the Dear
// ImGui io and draws the panels on the Presentation Thread (drain_input, render), where the single Dear ImGui context
// lives. Only neutral values cross the queue, so this module stays platform-independent; the Dear ImGui side is in
// the `ui` submodule.

pub mod backend;
#[cfg(nx_native)]
pub mod bcett;
pub mod byml;
pub mod game_thread;
pub mod output;
pub mod session;


// The editor's windows, drawn by host/overlay.rs. The rest of the editor uses no imgui and no host code, and no files
// but the mod's.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod ui;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod actor_panel;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod document;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod gizmo;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod journal;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use ui::{apply_input, render};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Whether the editor has focus.
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Where the game's picture is shown while the editor has focus: its Game window, as fractions of the window (x, y,
/// width, height from the top left). The game renders at that area's shape and is presented into it.
static PICTURE_AREA: Mutex<Option<[f32; 4]>> = Mutex::new(None);

/// The game picture's area while the editor has focus; None for the whole window.
pub fn picture_area() -> Option<[f32; 4]> {
    if !is_active() {
        return None;
    }
    *PICTURE_AREA.lock().ok()?
}

/// The editor's Game window now covers `area` (fractions of the window).
pub(crate) fn set_picture_area(area: Option<[f32; 4]>) {
    if let Ok(mut a) = PICTURE_AREA.lock() {
        *a = area.filter(|a| a[2] > 0.0 && a[3] > 0.0);
    }
}

/// How much of a picture of shape `picture` an area of shape `area` shows when the picture covers it (width and height,
/// as shares of the picture's): its middle, as much as fits. The picture is drawn at a shape the area had a frame before
/// (or, for a game that cannot follow, at its own), so the area is always filled, with no bars and nothing stretched.
pub fn cover(area: f32, picture: f32) -> [f32; 2] {
    if area > picture {
        [1.0, picture / area]
    } else {
        [area / picture, 1.0]
    }
}

/// Whether a drag of the mouse from where it is now steers what the game's picture shows: the game view then hides it.
static STEERS: AtomicBool = AtomicBool::new(false);

pub fn steers() -> bool {
    STEERS.load(Ordering::Relaxed)
}

pub fn set_steers(on: bool) {
    STEERS.store(on, Ordering::Relaxed);
}

/// Toggle editor focus; returns the new state. Host-free: the caller (the game view) drops any held game keys so the
/// game does not see one stuck across the handover.
pub fn toggle() -> bool {
    let next = !is_active();
    ACTIVE.store(next, Ordering::Relaxed);
    drain_input();
    if next {
        session::enter();
        // What was held when the editor last had focus, it did not see let go.
        (0..128).for_each(|code| push_input(InputEvent::Key(code, false)));
        (0..3).for_each(|button| push_input(InputEvent::MouseButton(button, false)));
        push_input(InputEvent::Mods { shift: false, ctrl: false, alt: false, sup: false });
    } else {
        session::leave();
        set_picture_area(None);
    }
    next
}

/// An input event, in platform-neutral terms, queued by the game view for the editor's Dear ImGui context.
#[derive(Clone, Copy)]
pub enum InputEvent {
    /// Mouse position as a fraction (0..1) of the rendered picture, top-left origin (the overlay scales it by the Dear
    /// ImGui display size). Letterboxing- and backing-scale-independent.
    MousePos(f32, f32),
    /// Button 0 = left, 1 = right, 2 = middle/other; down or up.
    MouseButton(u8, bool),
    /// Mouse movement while it steers (hidden, where it was), as fractions of the rendered picture.
    MouseSteer(f32, f32),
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

/// Queue an input event for the editor (called on the main thread while the editor has focus).
pub fn push_input(ev: InputEvent) {
    if let Ok(mut q) = INPUT.lock() {
        // Bounded, in case the overlay is not draining (headless, or a stalled present).
        if q.len() < 8192 {
            q.push(ev);
        }
    }
}

/// Take the queued events (called on the Presentation Thread before building the Dear ImGui frame).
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
