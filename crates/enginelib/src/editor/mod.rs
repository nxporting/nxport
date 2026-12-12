// In-engine editor: a top-level subsystem (not under host/) that turns the running game into an editor, drawn as a
// panel on the overlay's one Dear ImGui context (host/overlay.rs). This is the game-agnostic core — the focus state,
// the neutral input queue, the game-operations seam (backend.rs), and the mod-output writer (output.rs). Game-specific
// object access lives in the game's profile; the host-coupled panels are the `ui` submodule.
//
// Focus: the editor is off until toggled (F7 on macOS). While it has focus its panels are shown and it receives the
// keyboard and mouse instead of the game (host/controls_ui.rs routes input here and suppresses the game's).
//
// Threading: the game view queues input events on the main thread (push_input); the overlay drains them into the Dear
// ImGui io and draws the panels on the Presentation Thread (drain_input, render), where the single Dear ImGui context
// lives. Only neutral values cross the queue, so this module stays platform-independent; the Dear ImGui side is in
// the `ui` submodule.

pub mod backend;
pub mod bcett;
pub mod bake;
pub mod game_thread;
pub mod output;
pub mod session;


// The editor's one host-coupled piece: the Dear ImGui panels (drawn by host/overlay.rs at present). Everything else in
// this module is host-free (no imgui/host/std::fs beyond the mod's writes), so it can also be built as a patch the
// game loads itself.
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

/// `area` (pixels: x, y, width, height) narrowed to a picture of shape `aspect`, centred. A picture within 1% of the
/// area's shape fills it: fitted, it would leave a bar of a pixel or so.
pub fn fit(area: [f32; 4], aspect: f32) -> [f32; 4] {
    let [x, y, w, h] = area;
    if (w / h / aspect - 1.0).abs() < 0.01 {
        return area;
    }
    if w / h > aspect {
        let fw = h * aspect;
        [x + (w - fw) / 2.0, y, fw, h]
    } else {
        let fh = w / aspect;
        [x, y + (h - fh) / 2.0, w, fh]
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

// ---------------------------------------------------------------------------
// Live-memory access: guarded reads of the running game's memory. A bad address returns None
// instead of faulting. Headless-safe (no UI).
// ---------------------------------------------------------------------------

/// Whether [addr, addr+len) is entirely in one mapped, readable VM region (so a raw read won't fault). Covers the game
/// heap arena, not just the module range — live objects live in the heap, far above guest_end.
pub(crate) fn readable(addr: u64, len: u64) -> bool {
    if addr < 0x10000 || len == 0 {
        return false;
    }
    let Some(end) = addr.checked_add(len) else { return false };
    match unsafe { crate::guest::exec::crash_handler::vm_region(addr as usize) } {
        // vm_region returns the containing region or the next one above, so require start <= addr; prot bit 0 = read.
        Some((start, rend, prot)) => start as u64 <= addr && end <= rend as u64 && prot & 1 != 0,
        None => false,
    }
}

/// Read a u64 at a mapped guest address (any region); None if the page is unmapped/unreadable. Unaligned-safe.
pub(crate) fn read_u64(addr: u64) -> Option<u64> {
    readable(addr, 8).then(|| unsafe { (addr as *const u64).read_unaligned() })
}

pub(crate) fn read_u32(addr: u64) -> Option<u32> {
    readable(addr, 4).then(|| unsafe { (addr as *const u32).read_unaligned() })
}

pub(crate) fn read_f32(addr: u64) -> Option<f32> {
    read_u32(addr).map(f32::from_bits)
}

/// Write a u32 to a mapped, writable guest address (prot bit 1 = write); returns false without writing if the page is
/// not writable or not mapped. Used only for live edits the user triggers (e.g. moving an actor by its transform).
pub(crate) fn write_u32(addr: u64, val: u32) -> bool {
    let ok = matches!(
        unsafe { crate::guest::exec::crash_handler::vm_region(addr as usize) },
        Some((start, end, prot)) if start as u64 <= addr && addr + 4 <= end as u64 && prot & 2 != 0
    );
    if ok {
        unsafe { (addr as *mut u32).write_unaligned(val) };
    }
    ok
}

pub(crate) fn write_f32(addr: u64, val: f32) -> bool {
    write_u32(addr, val.to_bits())
}

/// Whether the 4-byte instruction at `addr` lies in a mapped, executable region (prot bit 2 = execute).
pub(crate) fn readable_exec(addr: usize) -> bool {
    matches!(
        unsafe { crate::guest::exec::crash_handler::vm_region(addr) },
        Some((start, end, prot)) if start <= addr && addr + 4 <= end && prot & 4 != 0
    )
}

/// Read a short NUL-terminated printable-ASCII string (e.g. an actor-name pointer). None if not printable ASCII.
pub(crate) fn read_cstr(addr: u64, max: usize) -> Option<String> {
    // Bound the scan to the mapped region so a name near a region edge does not fault.
    let region_end = unsafe { crate::guest::exec::crash_handler::vm_region(addr as usize) }
        .filter(|&(start, _, prot)| start as u64 <= addr && prot & 1 != 0)
        .map(|(_, end, _)| end as u64)?;
    let mut s = String::new();
    for i in 0..max as u64 {
        if addr + i >= region_end {
            break;
        }
        let c = unsafe { (addr as *const u8).add(i as usize).read() };
        if c == 0 {
            return (!s.is_empty()).then_some(s);
        }
        if !(0x20..0x7f).contains(&c) {
            return None;
        }
        s.push(c as char);
    }
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn a_picture_of_one_shape_is_centred_in_its_area() {
        assert_eq!(fit([0.0, 0.0, 200.0, 100.0], 1.0), [50.0, 0.0, 100.0, 100.0]);
        assert_eq!(fit([10.0, 20.0, 100.0, 200.0], 1.0), [10.0, 70.0, 100.0, 100.0]);
        assert_eq!(fit([0.0, 0.0, 160.0, 90.0], 16.0 / 9.0), [0.0, 0.0, 160.0, 90.0]);
        assert_eq!(fit([0.0, 0.0, 1001.0, 1000.0], 1.0), [0.0, 0.0, 1001.0, 1000.0]);
    }
}
