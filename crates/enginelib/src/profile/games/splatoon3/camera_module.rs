// The game's camera module (game::CameraModule, its parameters "game__CameraModuleParam"): fifteen cameras, the main one
// bound to the main view. A game state drives a camera by giving it a controller (the module's set-controller call); each
// frame the camera asks its controller for where it is (position, rotation, lens) and makes its sead::LookAtCamera and
// projection of that. The editor's camera is one more controller: it takes the main camera as the game's states do,
// flies a copy of the camera with agl's controls, and gives the controller it took the camera from back.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::guest::memory::{read_f32, read_u64, readable_exec};
use crate::profile::engines::modulesystem::editor::objects::View;
use crate::profile::given::{in_main, Given};
use crate::profile::libs::agl::utl::dev_tools::{ControlType, DevTools, Drag};

/// A sead::LookAtCamera's bytes: what is copied of the main camera's.
const LOOK_AT_SIZE: usize = 0x90;
/// What a controller gives a camera: where it is (3), its rotation (quaternion x, y, z, w), near, far, field of view,
/// how far ahead it looks, and what the game keeps after them.
const STATE_SIZE: usize = 0x4c;
const STATE_ROTATION: usize = 3;
const STATE_DISTANCE: usize = 10;

/// The editor's controller: an object of the game's controller interface (its vtable, filled at install).
#[repr(C, align(16))]
struct Object([AtomicU64; 2]);
static CONTROLLER: Object = Object([const { AtomicU64::new(0) }; 2]);
static VTABLE: [AtomicU64; VTABLE_SLOTS] = [const { AtomicU64::new(0) }; VTABLE_SLOTS];
const VTABLE_SLOTS: usize = 8;

/// The camera the editor flies (a copy of the main one's sead::LookAtCamera), the state the main camera had when taken,
/// and the controller it had.
#[repr(C, align(16))]
struct Bytes<const N: usize>([u8; N]);
static FLOWN: Mutex<Bytes<LOOK_AT_SIZE>> = Mutex::new(Bytes([0; LOOK_AT_SIZE]));
static TAKEN: Mutex<Bytes<STATE_SIZE>> = Mutex::new(Bytes([0; STATE_SIZE]));
static HAD: AtomicU64 = AtomicU64::new(0);

/// How the view is seen, as of the last frame.
static VIEW: Mutex<Option<View>> = Mutex::new(None);

// Hooks: none. The editor's controller methods are entered from the game's camera update.

/// Sets this up for the game, before its code runs.
pub unsafe fn install(mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: At) {
    let nothing = mem_space.make_hle_trampoline(crate::hle!(nothing(_))) as u64;
    for slot in &VTABLE {
        slot.store(nothing, Ordering::Relaxed);
    }
    VTABLE[addrs.method_update / 8].store(mem_space.make_hle_trampoline(crate::hle!(update(_))) as u64, Ordering::Relaxed);
    VTABLE[addrs.method_state / 8].store(mem_space.make_hle_trampoline(crate::hle!(state_of(_, _))) as u64, Ordering::Relaxed);
    CONTROLLER.0[0].store(VTABLE.as_ptr() as u64, Ordering::Relaxed);
    if AT.give(addrs) {
        crate::profile::engines::modulesystem::editor::camera::CAMERA.give(crate::profile::engines::modulesystem::editor::camera::Camera {
            state,
            set,
            drag,
            view,
            depth_range,
            eye,
        });
        crate::profile::game_thread::between_frames(see);
    }
}

fn controller() -> u64 {
    CONTROLLER.0.as_ptr() as u64
}

/// The module's main camera.
fn main_camera() -> Option<u64> {
    let module = read_u64(in_main(l().module)).filter(|&m| m != 0)?;
    read_u64(module + l().main_camera).filter(|&c| c != 0)
}

/// Whether the editor's controller has the main camera; None where there is none.
pub fn state() -> Option<bool> {
    let camera = main_camera()?;
    Some(read_u64(camera + l().controller) == Some(controller()))
}

/// Gives the main camera the editor's controller, from where the camera is; or the controller it had back. On the game's
/// main thread.
pub fn set(on: bool) {
    let Some(camera) = main_camera() else { return };
    let had = read_u64(camera + l().controller).unwrap_or(0);
    if (had == controller()) == on {
        return;
    }
    let to = if on {
        // SAFETY: the live camera's look-at camera and state, between two frames.
        unsafe {
            std::ptr::copy_nonoverlapping((camera + l().look_at) as *const u8, FLOWN.lock().unwrap().0.as_mut_ptr(), LOOK_AT_SIZE);
            std::ptr::copy_nonoverlapping((camera + l().state) as *const u8, TAKEN.lock().unwrap().0.as_mut_ptr(), STATE_SIZE);
        }
        HAD.store(had, Ordering::Relaxed);
        controller()
    } else {
        HAD.swap(0, Ordering::Relaxed)
    };
    // SAFETY: the game's call, with its live camera and a controller of its interface (or none).
    unsafe { crate::guest::call(in_main(l().set_controller) as usize, &[camera, to]) };
}

/// Moves the editor's camera by a drag of (x right, y up). On the game's main thread.
pub fn drag(what: Drag, by: [f32; 2]) {
    if state() != Some(true) {
        return;
    }
    let look_at = FLOWN.lock().unwrap().0.as_ptr() as u64;
    DevTools::drag_camera(look_at, what, by);
    make_matrix(look_at);
}

pub fn view() -> Option<View> {
    *VIEW.lock().unwrap()
}

/// The view's near and far planes: not read from this game's camera.
pub fn depth_range() -> Option<(f32, f32)> {
    None
}

/// Where the main camera is. On the game's thread.
pub fn eye() -> Option<[f32; 3]> {
    let at = main_camera()? + l().look_at + l().eye;
    Some([read_f32(at)?, read_f32(at + 4)?, read_f32(at + 8)?])
}

/// Whether the camera asked the editor's controller for where it is since the last frame.
static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Between two frames: a camera the module did not update (a pause stopping it: the world stands still for the editor)
/// still goes where the editor flies it, its look-at camera made as the module would; then how the main camera sees.
fn see() {
    if !ASKED.swap(false, Ordering::Relaxed) && state() == Some(true) {
        if let Some(camera) = main_camera() {
            // SAFETY: the controller's own update, then the flown look-at camera into the camera's, between two frames.
            unsafe {
                update(controller());
                let flown = FLOWN.lock().unwrap();
                std::ptr::copy_nonoverlapping(flown.0.as_ptr(), (camera + l().look_at) as *mut u8, LOOK_AT_SIZE);
            }
        }
    }
    *VIEW.lock().unwrap() = if crate::host::workspace::is_active() { seen() } else { None };
}

fn seen() -> Option<View> {
    let camera = main_camera()?;
    let (look_at, projection) = (camera + l().look_at, camera + l().projection);
    let floats = |at: u64, n: usize| (0..n as u64).map(|k| read_f32(at + 4 * k)).collect::<Option<Vec<f32>>>();
    let matrix: [f32; 12] = floats(look_at + l().matrix, 12)?.try_into().ok()?;
    let eye: [f32; 3] = floats(look_at + l().eye, 3)?.try_into().ok()?;
    View::of_camera(&matrix, eye, read_f32(projection + l().projection_fovy)?, read_f32(projection + l().projection_aspect)?)
}

/// The controller's methods the camera does not use from it.
unsafe extern "C" fn nothing(_controller: u64) {}

/// Each frame, before the camera asks where it is: the flown camera goes where agl's controls have it.
unsafe extern "C" fn update(_controller: u64) {
    if DevTools::held_as() != ControlType::Fly {
        return;
    }
    let look_at = FLOWN.lock().unwrap().0.as_ptr() as u64;
    DevTools::control_camera(look_at, ControlType::Fly);
    make_matrix(look_at);
}

/// Where the camera is: the state it had when taken, at the flown camera's place.
unsafe extern "C" fn state_of(_controller: u64, out: u64) {
    ASKED.store(true, Ordering::Relaxed);
    let mut state = [0f32; STATE_SIZE / 4];
    std::ptr::copy_nonoverlapping(TAKEN.lock().unwrap().0.as_ptr(), state.as_mut_ptr() as *mut u8, STATE_SIZE);
    let look_at = FLOWN.lock().unwrap().0.as_ptr() as u64;
    let v = |o: u64| [0, 1, 2].map(|k| read_f32(look_at + o + 4 * k).unwrap_or(0.0));
    let (from, to, up) = (v(l().eye), v(l().eye + 12), v(l().eye + 24));
    if let Some((rotation, distance)) = rotation_of(from, to, up) {
        state[..3].copy_from_slice(&from);
        state[STATE_ROTATION..STATE_ROTATION + 4].copy_from_slice(&rotation);
        state[STATE_DISTANCE] = distance;
    }
    std::ptr::copy_nonoverlapping(state.as_ptr() as *const u8, out as *mut u8, STATE_SIZE);
}

/// The camera's rotation (x, y, z, w) and how far ahead it looks: the camera looks along its rotated +z, up its rotated
/// +y, as the camera makes its look-at camera of them (main+0x1017434).
fn rotation_of(from: [f32; 3], to: [f32; 3], up: [f32; 3]) -> Option<([f32; 4], f32)> {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let unit = |a: [f32; 3]| {
        let n = dot(a, a).sqrt();
        (n > 0.0 && n.is_finite()).then(|| a.map(|v| v / n))
    };
    let ahead = [0, 1, 2].map(|k| to[k] - from[k]);
    let distance = dot(ahead, ahead).sqrt();
    let z = unit(ahead)?;
    let y = unit([0, 1, 2].map(|k| up[k] - z[k] * dot(up, z)))?;
    let x = cross(y, z);
    // Its matrix by rows, the axes as columns.
    let m = [x[0], y[0], z[0], x[1], y[1], z[1], x[2], y[2], z[2]];
    Some((crate::profile::engines::modulesystem::pre_actor::quaternion(&m), distance))
}

fn make_matrix(look_at: u64) {
    let method = read_u64(look_at).and_then(|v| read_u64(v + l().method_matrix)).filter(|&m| readable_exec(m as usize));
    if let Some(method) = method {
        // SAFETY: the camera's own method.
        unsafe { crate::guest::call(method as usize, &[look_at, look_at + l().matrix]) };
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The module's static instance, and its main camera.
    pub module: usize,
    pub main_camera: u64,
    /// (camera, controller): gives a camera its controller and binds it to its view.
    pub set_controller: usize,
    /// A camera's controller, the state its controller gave it, its sead::LookAtCamera and its projection.
    pub controller: u64,
    pub state: u64,
    pub look_at: u64,
    pub projection: u64,
    /// A controller's methods the camera calls each frame: (controller) and (controller, state out); vtable offsets.
    pub method_update: usize,
    pub method_state: usize,
    /// sead::LookAtCamera: its matrix (3x4 by rows), where it is (then where it looks and which way is up), and the method
    /// that makes the matrix of them.
    pub matrix: u64,
    pub eye: u64,
    pub method_matrix: u64,
    /// sead::PerspectiveProjection: its field of view up and down (radians), and its aspect.
    pub projection_fovy: u64,
    pub projection_aspect: u64,
}

pub static AT: Given<At> = Given::new();

fn l() -> &'static At {
    AT.get().expect("camera_module: not given")
}
