// agl::lyr::Renderer: agl's layers, each drawn from the game's camera or from a debug camera of its own, which goes on
// as the game's does. A layer gets a debug camera only where agl was given a debug heap, which retail never gives it;
// here agl is given one, and the debug cameras are moved by a drag of the mouse or a controller (DevTools).

use crate::profile::libs::sead::gfx::projection::PerspectiveProjection;
use crate::profile::libs::agl::utility::dev_tools::{DevTools, Drag};
use crate::guest::memory::{read_f32, read_u32, read_u64, write_u32};
use crate::profile::given::{in_main, Given};

/// The game's agl::lyr::Renderer.
#[derive(Clone, Copy)]
pub struct Renderer(u64);

/// The size of the debug heap: the game's later heaps have to fit beside it.
const DEBUG_HEAP_SIZE: u64 = 1 << 20;

impl Renderer {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        read_u64(in_main(AT.get()?.renderer)).filter(|&r| r != 0).map(Self)
    }

    // Members.

    /// The layers that have a debug camera.
    fn layers(&self) -> Vec<u64> {
        let Some(at) = AT.get() else { return Vec::new() };
        let (Some(count), Some(array)) = (read_u32(self.0 + at.layer_count), read_u64(self.0 + at.layers)) else {
            return Vec::new();
        };
        (0..count.min(64) as u64)
            .filter_map(|i| read_u64(array + i * 8).filter(|&l| l != 0))
            .filter(|layer| read_u64(layer + at.layer_debug).is_some_and(|d| d != 0))
            .collect()
    }

    /// The debug cameras that can be moved.
    fn movable(&self) -> Vec<u64> {
        let Some(at) = AT.get() else { return Vec::new() };
        let wanted = at.flag_debug_camera | at.flag_movable;
        self.layers()
            .into_iter()
            .filter(|layer| read_u32(layer + at.layer_flags).is_some_and(|f| f & wanted == wanted))
            .filter_map(|layer| Some(read_u64(layer + at.layer_debug)? + at.debug_camera))
            .collect()
    }

    /// Whether the layers are drawn from their debug cameras; None where they have none.
    pub fn debug_camera_state(&self) -> Option<bool> {
        if self.layers().is_empty() {
            return None;
        }
        read_u32(self.0 + AT.get()?.state).map(|s| s != 0)
    }

    fn debug_cameras_on(&self) -> bool {
        AT.get().is_some_and(|at| read_u32(self.0 + at.state).is_some_and(|s| s != 0))
    }

    // Methods.

    /// changeDebugCameraState.
    fn change_debug_camera_state(&self, on: bool) {
        let Some(at) = AT.get() else { return };
        // SAFETY: the live renderer, on the thread that runs it.
        unsafe { crate::guest::call(in_main(at.change_state) as usize, &[self.0, on as u64]) };
    }

    // Added methods.

    /// Draws the layers from their debug cameras, which start where the game's are, or from the game's again. On the
    /// game's main thread.
    pub fn set_debug_camera_state(&self, on: bool) {
        let Some(at) = AT.get() else { return };
        let layers = self.layers();
        if layers.is_empty() {
            return;
        }
        for layer in &layers {
            if let Some(f) = read_u32(layer + at.layer_flags).filter(|f| f & at.flag_print_camera != 0) {
                write_u32(layer + at.layer_flags, f & !at.flag_print_camera);
            }
        }
        let was = read_u32(self.0 + at.state);
        self.change_debug_camera_state(on);
        if !on || was != Some(0) {
            return;
        }
        for debug in layers.iter().filter_map(|layer| read_u64(layer + at.layer_debug)) {
            if let (Some(fovy), Some(aspect)) = (read_f32(debug + at.debug_fovy), read_f32(debug + at.debug_aspect)) {
                write_u32(debug + at.debug_fovy, (at.asked_fovy)(fovy, aspect).to_bits());
            }
        }
    }

    /// Moves the debug cameras by a drag of (x right, y up). On the game's main thread.
    pub fn drag_debug_cameras(&self, what: Drag, by: [f32; 2]) {
        for camera in self.movable() {
            DevTools::drag_camera(camera, what, by);
        }
    }

    /// Gives the debug cameras the aspects the game's have now: the window's shape changes while they are on.
    fn follow_aspect(&self) {
        let Some(at) = AT.get().filter(|_| self.debug_cameras_on()) else { return };
        for layer in self.layers() {
            if read_u32(layer + at.layer_flags).is_none_or(|f| f & at.flag_movable == 0) {
                continue;
            }
            let (Some(projection), Some(debug)) = (read_u64(layer + at.layer_projection), read_u64(layer + at.layer_debug)) else { continue };
            let Some(aspect) = PerspectiveProjection(projection as usize).aspect().and_then(|a| read_u32(a as u64)) else { continue };
            if (0.1..10.0).contains(&f32::from_bits(aspect)) && read_u32(debug + at.debug_aspect) != Some(aspect) {
                write_u32(debug + at.debug_aspect, aspect);
            }
        }
    }

    /// Makes DevTools' controller the one it moves the debug cameras with, as it is held now.
    fn give_controller(&self) {
        let Some(at) = AT.get().filter(|_| self.debug_cameras_on()) else { return };
        let controller = DevTools::controller();
        if read_u64(self.0 + at.controller) != Some(controller) {
            write_u32(self.0 + at.controller, controller as u32);
            write_u32(self.0 + at.controller + 4, (controller >> 32) as u32);
        }
        if let Some(f) = read_u32(self.0 + at.flags).filter(|f| f & at.flag_control_types == 0) {
            write_u32(self.0 + at.flags, f | at.flag_control_types);
        }
        write_u32(self.0 + at.control_type, DevTools::held_as() as u32);
    }
}

/// Between two frames.
fn update() {
    if let Some(r) = Renderer::instance() {
        r.follow_aspect();
        r.give_controller();
    }
}

// Hooks: agl's initialize now gets a debug heap first (sead::ExpHeap, "agl::DebugHeap").

#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, at: At) {
    const BL: u32 = 0x9400_0000;
    let (site, code, hook) = match at.debug_heap {
        DebugHeap::InitArg { call, call_code, .. } => (call, call_code, crate::hle!(initialize(_))),
        DebugHeap::LayerScoped { call, call_code, .. } => (call, call_code, crate::hle!(initialize_layer(_, _))),
    };
    if !AT.give(at) {
        return;
    }
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, site, &[code], vec![BL], 0, hook) {
        println!("[!] Debug camera: main+{site:#x}: {e}");
        return;
    }
    crate::profile::game_thread::each_frame(update);
}

/// A heap of DEBUG_HEAP_SIZE for agl's debug use, made from `parent`.
#[cfg(nx_runtime)]
unsafe fn make_debug_heap(at: &At, parent: u64) -> u64 {
    let name = c"agl::DebugHeap".as_ptr();
    let name = &raw const name as u64;
    crate::guest::call(in_main(at.heap_create) as usize, &[DEBUG_HEAP_SIZE, name, parent, 8, 1, 1])
}

#[cfg(nx_runtime)]
unsafe extern "C" fn initialize(arg: u64) {
    let Some(at) = AT.get() else { return };
    let DebugHeap::InitArg { initialize, arg_heap, arg_debug_heap, .. } = at.debug_heap else { return };
    let debug_heap = (arg + arg_debug_heap) as *mut u64;
    let parent = *((arg + arg_heap) as *const u64);
    if *debug_heap == 0 && parent != 0 {
        *debug_heap = make_debug_heap(at, parent);
    }
    crate::guest::call(in_main(initialize) as usize, &[arg]);
}

/// A layer's initialization with agl's debug heap in place, and only that: retail lacks agl's debug resources, which a
/// debug heap given to all of agl would have it load.
#[cfg(nx_runtime)]
unsafe extern "C" fn initialize_layer(layer: u64, heap: u64) -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static HEAP: AtomicU64 = AtomicU64::new(0);
    let Some(at) = AT.get() else { return 0 };
    let DebugHeap::LayerScoped { initialize, globals, global_debug_heap, .. } = at.debug_heap else { return 0 };
    if HEAP.load(Ordering::Relaxed) == 0 && heap != 0 {
        HEAP.store(make_debug_heap(at, heap), Ordering::Relaxed);
    }
    let field = read_u64(in_main(globals)).and_then(read_u64).filter(|&g| g != 0).map(|g| (g + global_debug_heap) as *mut u64);
    let before = field.map(|f| *f);
    if let Some(f) = field {
        *f = HEAP.load(Ordering::Relaxed);
    }
    let done = crate::guest::call(in_main(initialize) as usize, &[layer, heap]);
    if let (Some(f), Some(b)) = (field, before) {
        *f = b;
    }
    done
}

/// Where agl is given its debug heap.
pub enum DebugHeap {
    /// In agl's initialization argument (heap, debug heap): the call of agl's initialization, the instruction there, the
    /// function.
    InitArg { call: usize, call_code: u32, initialize: usize, arg_heap: u64, arg_debug_heap: u64 },
    /// Only while a layer initializes (layer, heap): that call, its instruction, the function, and agl's globals (a GOT
    /// slot) with their debug heap.
    LayerScoped { call: usize, call_code: u32, initialize: usize, globals: usize, global_debug_heap: u64 },
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Where agl is given its debug heap.
    pub debug_heap: DebugHeap,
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
    /// sead::ExpHeap::create(size, const SafeString& name, parent, alignment, direction, lock)
    pub heap_create: usize,
    /// Static pointer to agl::lyr::Renderer.
    pub renderer: usize,
    /// agl::lyr::Renderer::changeDebugCameraState(state)
    pub change_state: usize,
    /// The field of view the game asked for (degrees), of one as it is drawn and its aspect: where the profile widens it.
    pub asked_fovy: fn(f32, f32) -> f32,
}

pub static AT: Given<At> = Given::new();
