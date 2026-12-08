// In-engine editor: a top-level subsystem (not under host/) that turns the running game into an editor, drawn as a
// panel on the overlay's one Dear ImGui context (host/overlay.rs). This is the game-agnostic core — the focus state,
// the neutral input queue, the game-operations seam (backend.rs), and the mod-output writer (output.rs). Game-specific
// object access lives in profile/<game>/editor; the host-coupled panels are the `ui` submodule. Plan and progress:
// work/docs/EDITOR_PLAN.md.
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
pub mod breakpoint;
pub mod formats;
pub mod output;

// The editor's one host-coupled piece: the Dear ImGui panels (drawn by host/overlay.rs at present). Everything else in
// this module is host-free (no imgui/host/std::fs beyond ModBuilder's writes) so it can convert to a guest/exefs patch
// later — see work/docs/EDITOR_PLAN.md "Portability boundary".
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod ui;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use ui::{apply_input, render};

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

/// Whether the editor has focus.
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Toggle editor focus; returns the new state. Host-free: the caller (the game view) drops any held game keys so the
/// game does not see one stuck across the handover.
pub fn toggle() -> bool {
    let next = !is_active();
    ACTIVE.store(next, Ordering::Relaxed);
    drain_input();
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
// Live-memory access: reading the running game's object graph (RE of the live plane). Guarded to the guest
// reservation so a bad address returns None instead of faulting. Headless-safe (no UI). See EDITOR_PLAN.md.
// ---------------------------------------------------------------------------

/// The live banc PreActor manager pointer, captured at its init by a profile hook (0 until captured).
static LIVE_BANC_MANAGER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn set_banc_manager(ptr: u64) {
    LIVE_BANC_MANAGER.store(ptr, Ordering::Relaxed);
}

pub(crate) fn banc_manager() -> u64 {
    LIVE_BANC_MANAGER.load(Ordering::Relaxed)
}

pub(crate) fn guest_base() -> u64 {
    crate::guest::exec::crash_handler::get_guest_base() as u64
}

pub(crate) fn guest_end() -> u64 {
    crate::guest::loader::guest_end() as u64
}

/// Whether [addr, addr+len) is entirely in one mapped, readable VM region (so a raw read won't fault). Covers the game
/// heap arena, not just the module range — live objects (e.g. the banc manager) live in the heap, far above guest_end.
fn readable(addr: u64, len: u64) -> bool {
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

/// Whether `addr` is in a mapped, executable region (prot bit 2 = execute) — a valid place for a breakpoint.
pub(crate) fn readable_exec(addr: usize) -> bool {
    matches!(
        unsafe { crate::guest::exec::crash_handler::vm_region(addr) },
        Some((start, end, prot)) if start <= addr && addr + 4 <= end && prot & 4 != 0
    )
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
/// not writable or not mapped. Used only for live edits the user triggers (e.g. moving an actor by its Translate).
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

/// A finite float that could be a world coordinate: rejects NaN/inf and the huge values a pointer's low 32 bits float to.
fn coordish(f: f32) -> bool {
    f.is_finite() && (f == 0.0 || (f.abs() >= 1e-3 && f.abs() < 1.0e6))
}

/// Scan [addr, addr+len) at 4-byte stride for 3 consecutive f32 that look like a transform component (a Translate's big
/// xz anchors it); print each hit's offset so one run pins where the live transform sits relative to the PreActor.
fn scan_vec3(label: &str, addr: u64, len: u64) {
    let mut o = 0u64;
    while o + 12 <= len {
        if let (Some(a), Some(b), Some(c)) = (read_f32(addr + o), read_f32(addr + o + 4), read_f32(addr + o + 8)) {
            let big = [a, b, c].iter().filter(|v| v.abs() >= 1.0).count();
            if coordish(a) && coordish(b) && coordish(c) && big >= 1 {
                println!("[banc]   {label}+{o:#x}: vec3({a:.3}, {b:.3}, {c:.3})");
            }
        }
        o += 4;
    }
}

/// Scan [addr, addr+len) for qwords that are string pointers, and the inline bytes themselves, printing any readable
/// ASCII string with its offset — the Gyaml actor name anchors a real PreActor, naming the live layout's name field.
fn scan_strings(label: &str, addr: u64, len: u64) {
    let mut o = 0u64;
    while o < len {
        if let Some(v) = read_u64(addr + o) {
            if let Some(s) = read_cstr(v, 48) {
                if s.len() >= 3 {
                    println!("[banc]   {label}+{o:#x} ->str \"{s}\"");
                }
            }
        }
        if let Some(s) = read_cstr(addr + o, 48) {
            if s.len() >= 3 {
                println!("[banc]   {label}+{o:#x} =str \"{s}\"");
            }
        }
        o += 8;
    }
}

/// Read a short NUL-terminated printable-ASCII string (e.g. a Gyaml name pointer). None if not printable ASCII.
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

/// Headless RE dump of the live banc PreActor manager: its candidate count/array (and hash-index), the manager struct,
/// and the first few array entries (both as pointers-to-structs and inline) as u64/f32 with any ASCII noted — to find
/// the runtime Gyaml-name and transform offsets. Triggered by --editor-banc-dump=<frame>. Remove once the layout is
/// pinned (an investigation probe).
pub(crate) fn banc_dump() {
    let mgr = banc_manager();
    println!("[banc] manager = {mgr:#x}  (guest_base {:#x}, end {:#x})", guest_base(), guest_end());
    if mgr == 0 {
        println!("[banc] manager not captured (the init hook did not fire)");
        return;
    }
    println!(
        "[banc] +0x140 count={:?}  +0x148 array={:#x?}  +0x150 hcount={:?}  +0x158 hidx={:#x?}",
        read_u32(mgr + 0x140),
        read_u64(mgr + 0x148),
        read_u32(mgr + 0x150),
        read_u64(mgr + 0x158),
    );
    // The whole manager struct up to past the hash-index and the visitor/ctx the worker (FUN_00b77d70) feeds to the
    // actor parser (sub_b78cbc): +0x148 is an array of 0x2e0-byte map-unit records (resources), not a pointer array;
    // the real actor registry is reached through the visitor at +0x1b8 (its vtable[0] stores each parsed actor).
    println!("[banc] manager struct @ {mgr:#x}:");
    dump_region(mgr, 0x230);
    // The worker's visitor (+0x1b8) and ctx (+0x1d8): print each sub-object's vtable[0..4] function addresses (the
    // registration fn to hook next) and scan them + their pointees for the actor array (Gyaml name + Translate vec3).
    for (name, coff) in [("visitor", 0x1b8u64), ("ctx", 0x1d8)] {
        let obj = mgr + coff;
        println!("[banc] {name} @ {obj:#x}:");
        dump_region(obj, 0x40);
        if let Some(vt) = read_u64(obj) {
            if readable(vt, 0x28) {
                let fns: Vec<String> = (0..5).map(|k| format!("{:#x}", read_u64(vt + k * 8).unwrap_or(0))).collect();
                println!("[banc]   {name} vtable {vt:#x} fns[0..5] = [{}]", fns.join(", "));
            }
        }
        explore(name, obj, 2);
    }
    // One map-unit record at the real 0x2e0 stride, for context (resources + the unit's bcett path, not actors).
    if let Some(arr) = read_u64(mgr + 0x148) {
        if readable(arr, 0x40) {
            println!("[banc] unit[0] @ {arr:#x} (0x2e0 stride):");
            dump_region(arr, 0x40);
            scan_strings("unit[0]", arr, 0x2e0);
        }
    }
}

/// Walk a live object: dump it, scan for a coordinate-like vec3 and strings (a Gyaml name + Translate anchor an actor),
/// and recurse `depth` levels through its pointer fields. The headless way to find the actor registry's live layout.
pub(crate) fn explore(label: &str, addr: u64, depth: u32) {
    if depth == 0 || !readable(addr, 0x40) {
        return;
    }
    scan_vec3(label, addr, 0x80);
    scan_strings(label, addr, 0x80);
    let mut o = 0u64;
    while o < 0x60 {
        if let Some(q) = read_u64(addr + o) {
            if q != addr && readable(q, 0x40) {
                explore(&format!("{label}+{o:#x}->"), q, depth - 1);
            }
        }
        o += 8;
    }
}

/// Log `len` bytes at `addr` as rows of u64 hex + two f32, noting any slot that points to readable ASCII.
fn dump_region(addr: u64, len: u64) {
    let mut off = 0u64;
    while off < len {
        match read_u64(addr + off) {
            Some(v) => {
                let f0 = f32::from_bits(v as u32);
                let f1 = f32::from_bits((v >> 32) as u32);
                let note = read_cstr(v, 32).map(|s| format!("  \"{s}\"")).unwrap_or_default();
                println!("[banc]   +{off:03x}  {v:016x}  {f0:>13.4} {f1:>13.4}{note}");
            }
            None => println!("[banc]   +{off:03x}  <unreadable>"),
        }
        off += 8;
    }
}
