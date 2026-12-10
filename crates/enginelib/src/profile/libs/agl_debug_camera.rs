// agl's debug camera: every layer can be drawn from a camera of its own, which a drag of the mouse moves, in place of the
// game's; or a controller, which turns it about what it looks at or flies it. Retail games keep it, but a layer gets its debug camera only where agl was given a debug heap, which
// development builds made. Here agl is given one.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use crate::editor::{read_u32, read_u64, write_u32};

/// Where the game's functions are (main + offset).
pub struct Addrs {
    /// The call of agl's initialization, the instruction there, and the function.
    pub initialize_call: usize,
    pub initialize_call_code: u32,
    pub initialize: usize,
    /// sead::ExpHeap::create(size, const SafeString& name, parent, alignment, direction, lock)
    pub heap_create: usize,
    /// Static pointer to agl::lyr::Renderer.
    pub renderer: usize,
    /// agl::lyr::Renderer::changeDebugCameraState(state)
    pub change_state: usize,
    /// Moves a camera by a drag: (camera, const Vector2f& drag, float pan, float rotate, float dolly)
    pub drag: usize,
}

static ADDRS: OnceLock<Addrs> = OnceLock::new();

/// agl's initialization argument: the heap it allocates from, and the debug heap.
const ARG_HEAP: u64 = 0x0;
const ARG_DEBUG_HEAP: u64 = 0x10;
/// The game's later heaps have to fit beside it.
const DEBUG_HEAP_SIZE: u64 = 1 << 20;

/// agl::lyr::Renderer fields.
const LAYER_COUNT: u64 = 0x20;
const LAYERS: u64 = 0x28;
const FLAGS: u64 = 0x200;
const STATE: u64 = 0x4a8;
const CONTROL_TYPE: u64 = 0x4ac;
const CONTROLLER: u64 = 0x4b0;
/// Renderer flag: the controller's control type may be other than the first.
const FLAG_CONTROL_TYPES: u32 = 1 << 8;
/// agl::lyr::Layer fields.
const LAYER_FLAGS: u64 = 0x88;
const LAYER_DEBUG: u64 = 0x1f0;
/// Layer flags: prints its camera on the screen (with a font retail games do not have), is drawn from its debug camera,
/// has one that can be moved.
const FLAG_PRINT_CAMERA: u32 = 1 << 13;
const FLAG_DEBUG_CAMERA: u32 = 1 << 16;
const FLAG_MOVABLE: u32 = 1 << 17;
/// The debug camera in a layer's debug information.
const DEBUG_CAMERA: u64 = 0x98;

/// The sead::Controller the debug cameras are moved with, which development builds gave the renderer: what the renderer
/// reads of it are the buttons held and the sticks.
static CONTROLLER_STATE: [AtomicU32; 0x80] = [const { AtomicU32::new(0) }; 0x80];
const BUTTONS_HELD: usize = 0x114;
const LEFT_STICK: usize = 0x120;
const RIGHT_STICK: usize = 0x128;
/// Buttons: the camera rises, sinks; nearer to what it looks at, farther (flying: slower, faster).
const BUTTON_RISE: u32 = 1 << 0;
const BUTTON_SINK: u32 = 1 << 1;
const BUTTON_NEARER: u32 = 1 << 3;
const BUTTON_FARTHER: u32 = 1 << 4;

/// agl::utl::DevTools::CameraControlType: what the controller does to the cameras.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ControlType {
    /// Turns them about what they look at.
    Orbit = 0,
    /// Turns them where they are, and flies.
    Fly = 1,
}

/// What the controller is held at.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Held {
    /// The left stick turns the cameras (x right, y up).
    pub turn: [f32; 2],
    /// The right stick moves them (x right, y ahead).
    pub go: [f32; 2],
    /// Rises (positive) or sinks.
    pub rise: f32,
    /// Farther from what they look at (positive), or nearer.
    pub away: f32,
}

/// What a drag does to the camera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drag {
    Pan,
    Rotate,
    Dolly,
}

/// Gives agl a debug heap.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: Addrs) {
    const BL: u32 = 0x9400_0000;
    let (site, code) = (addrs.initialize_call, addrs.initialize_call_code);
    if ADDRS.set(addrs).is_err() {
        return;
    }
    if let Err(e) = crate::profile::games::totk::frame_time::replace_with_call(
        base,
        mem_space,
        site,
        &[code],
        vec![BL],
        0,
        crate::hle!(initialize(_)),
    ) {
        println!("[!] Debug camera: main+{site:#x}: {e}");
    }
}

unsafe extern "C" fn initialize(arg: u64) {
    let Some(a) = ADDRS.get() else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let name = c"agl::DebugHeap".as_ptr();
    let debug_heap = (arg + ARG_DEBUG_HEAP) as *mut u64;
    let parent = *((arg + ARG_HEAP) as *const u64);
    if *debug_heap == 0 && parent != 0 {
        let name = &raw const name as u64;
        *debug_heap = crate::guest::call(base + a.heap_create, &[DEBUG_HEAP_SIZE, name, parent, 8, 1, 1]);
    }
    crate::guest::call(base + a.initialize, &[arg]);
}

fn renderer() -> Option<u64> {
    let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
    let a = ADDRS.get().filter(|_| base != 0)?;
    read_u64(base + a.renderer as u64).filter(|&r| r != 0)
}

/// The layers that have a debug camera.
fn layers(renderer: u64) -> Vec<u64> {
    let (Some(count), Some(array)) = (read_u32(renderer + LAYER_COUNT), read_u64(renderer + LAYERS)) else {
        return Vec::new();
    };
    (0..count.min(64) as u64)
        .filter_map(|i| read_u64(array + i * 8).filter(|&l| l != 0))
        .filter(|l| read_u64(l + LAYER_DEBUG).is_some_and(|d| d != 0))
        .collect()
}

/// Whether the layers are drawn from their debug cameras; None where they have none.
pub fn state() -> Option<bool> {
    let r = renderer()?;
    if layers(r).is_empty() {
        return None;
    }
    read_u32(r + STATE).map(|s| s != 0)
}

/// Draws the layers from their debug cameras, which start where the game's are, or from the game's again. On the game's
/// main thread.
pub fn set_state(on: bool) {
    let (Some(a), Some(r)) = (ADDRS.get(), renderer()) else { return };
    let layers = layers(r);
    if layers.is_empty() {
        return;
    }
    for l in layers {
        if let Some(f) = read_u32(l + LAYER_FLAGS).filter(|f| f & FLAG_PRINT_CAMERA != 0) {
            write_u32(l + LAYER_FLAGS, f & !FLAG_PRINT_CAMERA);
        }
    }
    let base = crate::guest::exec::crash_handler::get_guest_base();
    // SAFETY: the live renderer, on the thread that runs it.
    unsafe { crate::guest::call(base + a.change_state, &[r, on as u64]) };
}

/// The cameras that can be moved.
fn movable(renderer: u64) -> Vec<u64> {
    let wanted = FLAG_DEBUG_CAMERA | FLAG_MOVABLE;
    layers(renderer)
        .into_iter()
        .filter(|l| read_u32(l + LAYER_FLAGS).is_some_and(|f| f & wanted == wanted))
        .filter_map(|l| Some(read_u64(l + LAYER_DEBUG)? + DEBUG_CAMERA))
        .collect()
}

/// Holds the controller as `held`, with the control type `control`. On the game's main thread.
pub fn hold(control: ControlType, held: Held) {
    let Some(r) = renderer() else { return };
    let set = |at: usize, v: u32| CONTROLLER_STATE[at / 4].store(v, Ordering::Relaxed);
    let pressed = |on: bool, button| if on { button } else { 0 };
    set(
        BUTTONS_HELD,
        pressed(held.rise > 0.0, BUTTON_RISE)
            | pressed(held.rise < 0.0, BUTTON_SINK)
            | pressed(held.away < 0.0, BUTTON_NEARER)
            | pressed(held.away > 0.0, BUTTON_FARTHER),
    );
    for (stick, [x, y]) in [(LEFT_STICK, held.turn), (RIGHT_STICK, held.go)] {
        set(stick, x.to_bits());
        set(stick + 4, y.to_bits());
    }
    let controller = CONTROLLER_STATE.as_ptr() as u64;
    if read_u64(r + CONTROLLER) != Some(controller) {
        write_u32(r + CONTROLLER, controller as u32);
        write_u32(r + CONTROLLER + 4, (controller >> 32) as u32);
    }
    if let Some(f) = read_u32(r + FLAGS).filter(|f| f & FLAG_CONTROL_TYPES == 0) {
        write_u32(r + FLAGS, f | FLAG_CONTROL_TYPES);
    }
    write_u32(r + CONTROL_TYPE, control as u32);
}

/// Moves the debug cameras by a drag of (x right, y up). On the game's main thread.
pub fn drag(what: Drag, by: [f32; 2]) {
    let (Some(a), Some(r)) = (ADDRS.get(), renderer()) else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let amount = |w| if what == w { 1.0 } else { 0.0 };
    let amounts = [amount(Drag::Pan), amount(Drag::Rotate), amount(Drag::Dolly)];
    for camera in movable(r) {
        // SAFETY: a live layer's camera, on the thread that runs it.
        unsafe { crate::guest::call_with_f32s(base + a.drag, &[camera, by.as_ptr() as u64], &amounts) };
    }
}
