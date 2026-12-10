// agl's debug camera: every layer can be drawn from a camera of its own, which a drag of the mouse moves, in place of the
// game's. Retail games keep it, but a layer gets its debug camera only where agl was given a debug heap, which
// development builds made. Here agl is given one.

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
const STATE: u64 = 0x4a8;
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

/// Moves the debug cameras by a drag of (x right, y up). On the game's main thread.
pub fn drag(what: Drag, by: [f32; 2]) {
    let (Some(a), Some(r)) = (ADDRS.get(), renderer()) else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let amount = |w| if what == w { 1.0 } else { 0.0 };
    for l in layers(r) {
        let wanted = FLAG_DEBUG_CAMERA | FLAG_MOVABLE;
        if read_u32(l + LAYER_FLAGS).is_none_or(|f| f & wanted != wanted) {
            continue;
        }
        let Some(debug) = read_u64(l + LAYER_DEBUG) else { continue };
        let amounts = [amount(Drag::Pan), amount(Drag::Rotate), amount(Drag::Dolly)];
        // SAFETY: a live layer's camera, on the thread that runs it.
        unsafe { crate::guest::call_with_f32s(base + a.drag, &[debug + DEBUG_CAMERA, by.as_ptr() as u64], &amounts) };
    }
}
