// agl's debug camera: every layer can be drawn from a camera of its own in place of the game's, which goes on as it was.
// A drag of the mouse or a controller moves it (agl_camera_control). Retail games keep it, but a layer gets its debug
// camera only where agl was given a debug heap, which development builds made. Here agl is given one.

use std::sync::OnceLock;

use super::agl_camera_control::{self as control, Drag};
use crate::guest::memory::{read_f32, read_u32, read_u64, write_u32};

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
    /// The field of view the game asked for (degrees), of one as it is drawn and its aspect: where the profile widens it.
    pub asked_fovy: fn(f32, f32) -> f32,
}

static ADDRS: OnceLock<Addrs> = OnceLock::new();

/// Where a version of the library keeps what this reads (offsets, bits), given by the game's profile.
pub struct Layout {
    /// agl's initialization argument: the heap it allocates from, and the debug heap.
    pub arg_heap: u64,
    pub arg_debug_heap: u64,
    /// agl::lyr::Renderer fields.
    pub layer_count: u64,
    pub layers: u64,
    pub flags: u64,
    pub state: u64,
    pub control_type: u64,
    pub controller: u64,
    /// Renderer flag: the controller's control type may be other than the first.
    pub flag_control_types: u32,
    /// agl::lyr::Layer fields.
    pub layer_flags: u64,
    pub layer_debug: u64,
    /// Layer flags: prints its camera on the screen (with a font retail games do not have), is drawn from its debug camera,
    /// has one that can be moved.
    pub flag_print_camera: u32,
    pub flag_debug_camera: u32,
    pub flag_movable: u32,
    pub layer_projection: u64,
    /// The debug camera in a layer's debug information, and what its projection is made from: copies of the game's, made when
    /// the camera is switched on.
    pub debug_camera: u64,
    pub debug_fovy: u64,
    pub debug_aspect: u64,
    /// sead::PerspectiveProjection: its aspect.
    pub projection_aspect: u64,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

fn l() -> &'static Layout {
    LAYOUT.get().expect("agl_debug_camera: no layout given")
}

/// The game's later heaps have to fit beside it.
const DEBUG_HEAP_SIZE: u64 = 1 << 20;

/// Gives agl a debug heap.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: Addrs) {
    const BL: u32 = 0x9400_0000;
    let (site, code) = (addrs.initialize_call, addrs.initialize_call_code);
    if ADDRS.set(addrs).is_err() {
        return;
    }
    if let Err(e) = crate::guest::hook::replace_with_call(
        base,
        mem_space,
        site,
        &[code],
        vec![BL],
        0,
        crate::hle!(initialize(_)),
    ) {
        println!("[!] Debug camera: main+{site:#x}: {e}");
        return;
    }
    crate::profile::game_thread::each_frame(follow_aspect);
    crate::profile::game_thread::each_frame(give_controller);
}

/// Gives the debug cameras the aspects the game's have now: the window's shape changes while they are on.
fn follow_aspect() {
    let Some(r) = renderer().filter(|r| read_u32(r + l().state).is_some_and(|s| s != 0)) else { return };
    for layer in layers(r) {
        if read_u32(layer + l().layer_flags).is_none_or(|f| f & l().flag_movable == 0) {
            continue;
        }
        let (Some(projection), Some(debug)) = (read_u64(layer + l().layer_projection), read_u64(layer + l().layer_debug)) else { continue };
        let Some(aspect) = read_u32(projection + l().projection_aspect) else { continue };
        if (0.1..10.0).contains(&f32::from_bits(aspect)) && read_u32(debug + l().debug_aspect) != Some(aspect) {
            write_u32(debug + l().debug_aspect, aspect);
        }
    }
}

unsafe extern "C" fn initialize(arg: u64) {
    let Some(a) = ADDRS.get() else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let name = c"agl::DebugHeap".as_ptr();
    let debug_heap = (arg + l().arg_debug_heap) as *mut u64;
    let parent = *((arg + l().arg_heap) as *const u64);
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
    let (Some(count), Some(array)) = (read_u32(renderer + l().layer_count), read_u64(renderer + l().layers)) else {
        return Vec::new();
    };
    (0..count.min(64) as u64)
        .filter_map(|i| read_u64(array + i * 8).filter(|&l| l != 0))
        .filter(|layer| read_u64(layer + l().layer_debug).is_some_and(|d| d != 0))
        .collect()
}

/// Whether the layers are drawn from their debug cameras; None where they have none.
pub fn state() -> Option<bool> {
    let r = renderer()?;
    if layers(r).is_empty() {
        return None;
    }
    read_u32(r + l().state).map(|s| s != 0)
}

/// Draws the layers from their debug cameras, which start where the game's are, or from the game's again. On the game's
/// main thread.
pub fn set_state(on: bool) {
    let (Some(a), Some(r)) = (ADDRS.get(), renderer()) else { return };
    let layers = layers(r);
    if layers.is_empty() {
        return;
    }
    for layer in &layers {
        if let Some(f) = read_u32(layer + l().layer_flags).filter(|f| f & l().flag_print_camera != 0) {
            write_u32(layer + l().layer_flags, f & !l().flag_print_camera);
        }
    }
    let base = crate::guest::exec::crash_handler::get_guest_base();
    let was = read_u32(r + l().state);
    // SAFETY: the live renderer, on the thread that runs it.
    unsafe { crate::guest::call(base + a.change_state, &[r, on as u64]) };
    if !on || was != Some(0) {
        return;
    }
    for debug in layers.iter().filter_map(|layer| read_u64(layer + l().layer_debug)) {
        if let (Some(fovy), Some(aspect)) = (read_f32(debug + l().debug_fovy), read_f32(debug + l().debug_aspect)) {
            write_u32(debug + l().debug_fovy, (a.asked_fovy)(fovy, aspect).to_bits());
        }
    }
}

/// The cameras that can be moved.
fn movable(renderer: u64) -> Vec<u64> {
    let wanted = l().flag_debug_camera | l().flag_movable;
    layers(renderer)
        .into_iter()
        .filter(|layer| read_u32(layer + l().layer_flags).is_some_and(|f| f & wanted == wanted))
        .filter_map(|layer| Some(read_u64(layer + l().layer_debug)? + l().debug_camera))
        .collect()
}

/// Between two frames: the controller is the renderer's, to move the debug cameras with.
fn give_controller() {
    let Some(r) = renderer().filter(|r| read_u32(r + l().state).is_some_and(|s| s != 0)) else { return };
    let controller = control::controller();
    if read_u64(r + l().controller) != Some(controller) {
        write_u32(r + l().controller, controller as u32);
        write_u32(r + l().controller + 4, (controller >> 32) as u32);
    }
    if let Some(f) = read_u32(r + l().flags).filter(|f| f & l().flag_control_types == 0) {
        write_u32(r + l().flags, f | l().flag_control_types);
    }
    write_u32(r + l().control_type, control::held_as() as u32);
}

/// Moves the debug cameras by a drag of (x right, y up). On the game's main thread.
pub fn drag(what: Drag, by: [f32; 2]) {
    let Some(r) = renderer() else { return };
    for camera in movable(r) {
        control::drag(camera, what, by);
    }
}
