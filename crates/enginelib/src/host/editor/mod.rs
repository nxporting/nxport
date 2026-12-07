// In-engine editor: an overlay (the one Dear ImGui context, host/overlay.rs) that turns the running game into an
// editor. This is the game-agnostic core — a registry of editor modes, input routed from the game view, and a writer
// that turns the edits into a standard mod folder (horizon::fs::mods). Game-specific modes layer on under
// profile/<game>/editor. Plan and progress: work/docs/EDITOR_PLAN.md.
//
// Focus: the editor is off until toggled (F7 on macOS). While it has focus its panels are shown and it receives the
// keyboard and mouse instead of the game (host/controls_ui.rs routes input here and suppresses the game's).
//
// Threading: the game view queues input events on the main thread (push_input); the overlay drains them into the Dear
// ImGui io and draws the panels on the Presentation Thread (drain_input, render), where the single Dear ImGui context
// lives. Only neutral values cross the queue, so this module stays platform-independent; the Dear ImGui side is in
// imgui_ui.rs.

pub mod output;

#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod imgui_ui;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub use imgui_ui::{apply_input, render};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Whether the editor has focus.
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Toggle editor focus; returns the new state. Drops any held keys so the game does not see a key stuck down across
/// the handover.
pub fn toggle() -> bool {
    let next = !is_active();
    ACTIVE.store(next, Ordering::Relaxed);
    crate::host::input::clear_keys();
    drain_input();
    next
}

/// An input event, in platform-neutral terms, queued by the game view for the editor's Dear ImGui context.
#[derive(Clone, Copy)]
pub enum InputEvent {
    /// Mouse position in window points, top-left origin.
    MousePos(f32, f32),
    /// Button 0 = left, 1 = right, 2 = middle/other; down or up.
    MouseButton(u8, bool),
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
