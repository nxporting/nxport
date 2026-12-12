// The camera of the terrain module's editor. Development had an actor for it, TerrainEditCamera, which the module made and
// registered with the camera manager, and which took the main view over while the editor was used. Retail games have all of
// it but the actor: here the module makes it of the camera actor they do have that is as plain.

use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;

use crate::editor::{read_u64, readable, readable_exec};
use crate::profile::libs::agl_camera_control::{self as control, ControlType, Drag};
use crate::profile::libs::agl_debug_camera;

/// Where the game's functions are (main + offset).
pub struct Addrs {
    /// Points at the static pointer to the camera manager.
    pub manager: usize,
    /// (int* out, priority): its place among the manager's.
    pub priority: usize,
    /// (manager, view's name): the camera the view has, or -1
    pub camera_of: usize,
    /// (manager, camera, view's name, const int& priority)
    pub ask_for: usize,
    /// (manager, view's name, const int& priority)
    pub let_go: usize,
    /// The name of the module's actor, in its configuration.
    pub actor: usize,
    /// sead::LookAtCamera's vtable.
    pub look_at_camera: usize,
    /// Where a terrain scene asks whether it is the one edited, which is loaded around the view's camera and not the player's
    /// (its component in x19): `ldr w8, [x0, #0x948]; tbz w8, #5; tbz w8, #4; bl`.
    pub edited: usize,
    pub edited_code: [u32; 4],
    pub pause: super::pause::Addrs,
    /// The camera the module registers, and the view it takes over.
    pub camera: u32,
    pub view: &'static CStr,
}

/// The actor retail games lack, and the one they have.
const ACTOR: &CStr = c"TerrainEditCamera";
const ACTOR_HAD: &CStr = c"RECCamera";

/// The manager's priorities: the editor's, and those the view is let go of and given back at.
const PRIORITY_EDITOR: u64 = 10;
const PRIORITY_LET_GO: u64 = 100;
const PRIORITY_GIVE_BACK: u64 = 50;
/// The manager's cameras: each one's sead::LookAtCamera and projection.
const CAMERAS: u64 = 0x238;
const CAMERA_STRIDE: u64 = 0x20;
const CAMERA_MAX: u32 = 32;
const LOOK_AT: u64 = 0x8;
const PROJECTION: u64 = 0x10;
/// sead::LookAtCamera: its matrix, where it is and looks and which way is up, the first two again as doubles; and the
/// method that makes the matrix of them.
const MATRIX: u64 = 0x8;
const PLACE: std::ops::Range<u64> = 0x38..0x5c;
const PLACE_F64: std::ops::Range<u64> = 0x60..0x90;
const METHOD_MATRIX: u64 = 0x20;
const EYE: u64 = 0x38;
/// sead::PerspectiveProjection: that its matrix is to be made again; and near to offset, what it is made of.
const PROJECTION_DIRTY: u64 = 0x8;
const PROJECTION_OF: std::ops::Range<u64> = 0x98..0xbc;

static ADDRS: OnceLock<Addrs> = OnceLock::new();
/// Whether the camera has the view, and the camera that had it.
static ON: AtomicBool = AtomicBool::new(false);
static HAD_VIEW: AtomicU32 = AtomicU32::new(0);

/// Sets this up for the game, before its code runs.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: Addrs) {
    let name = (base + addrs.actor) as *mut u8;
    let was = ACTOR.to_bytes_with_nul();
    if std::slice::from_raw_parts(name, was.len()) != was {
        println!("[!] Editor camera: main+{:#x}: unexpected name", addrs.actor);
        return;
    }
    let had = ACTOR_HAD.to_bytes_with_nul();
    std::ptr::copy_nonoverlapping(had.as_ptr(), name, had.len());
    const MOV_X0_X19: u32 = 0xaa13_03e0;
    const BL: u32 = 0x9400_0000;
    const NOP: u32 = 0xd503_201f;
    let code = vec![MOV_X0_X19, BL, NOP, NOP];
    let (site, was, hook) = (addrs.edited, addrs.edited_code, crate::hle!(edited(_)));
    if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, site, &was, code, 1, hook) {
        println!("[!] Editor camera: main+{site:#x}: {e}");
    }
    if ADDRS.set(addrs).is_ok() {
        crate::editor::game_thread::between_frames(update);
    }
}

/// A terrain component's actor, and its scene.
const COMPONENT_ACTOR: u64 = 0x18;
const COMPONENT_SCENE: u64 = 0x28;

/// A terrain component's scene, where it is edited: all of them are while the camera has the view; and their actors go on
/// loading it while the world stands still.
#[cfg(nx_runtime)]
unsafe extern "C" fn edited(component: u64) -> u64 {
    let scene = *((component + COMPONENT_SCENE) as *const u64);
    if crate::editor::is_active() {
        super::starting::goes_on(*((component + COMPONENT_ACTOR) as *const u64));
    }
    if ON.load(Ordering::Relaxed) {
        scene
    } else {
        !scene
    }
}

fn base() -> usize {
    crate::guest::exec::crash_handler::get_guest_base()
}

fn manager(a: &Addrs) -> Option<u64> {
    read_u64((base() + a.manager) as u64).and_then(read_u64).filter(|&m| m != 0)
}

/// A registered camera's sead::LookAtCamera and projection.
fn camera(a: &Addrs, id: u32) -> Option<(u64, u64)> {
    let entry = read_u64(manager(a)? + CAMERAS + id.min(CAMERA_MAX - 1) as u64 * CAMERA_STRIDE).filter(|&e| e != 0)?;
    let (look_at, projection) = (read_u64(entry + LOOK_AT)?, read_u64(entry + PROJECTION)?);
    let known = read_u64(look_at)? == (base() + a.look_at_camera) as u64;
    (known && readable(look_at, PLACE_F64.end) && readable(projection, PROJECTION_OF.end)).then_some((look_at, projection))
}

/// Whether the camera has the view; None where there is none.
pub fn state() -> Option<bool> {
    let a = ADDRS.get()?;
    camera(a, a.camera)?;
    Some(ON.load(Ordering::Relaxed))
}

/// Gives the camera the view, from where the one is that has it; or gives that the view back. On the game's main thread.
pub fn set(on: bool) {
    let Some(a) = ADDRS.get() else { return };
    let (Some(manager), Some((look_at, _))) = (manager(a), camera(a, a.camera)) else { return };
    if ON.load(Ordering::Relaxed) == on {
        return;
    }
    let call = |at: usize, args: &[u64]| unsafe { crate::guest::call(base() + at, args) };
    let priority = |p: u64| {
        let mut out = 0u32;
        call(a.priority, &[&raw mut out as u64, p]);
        out
    };
    let name = [a.view.as_ptr() as u64, a.view.count_bytes() as u64 + 1];
    let name = name.as_ptr() as u64;
    if on {
        let had = call(a.camera_of, &[manager, name]) as u32;
        let Some((from, _)) = camera(a, had) else { return };
        // SAFETY: the game's live cameras, checked to be readable, on the thread that runs them.
        unsafe {
            copy(from, look_at, PLACE);
            copy(from, look_at, PLACE_F64);
        }
        make_matrix(look_at);
        HAD_VIEW.store(had, Ordering::Relaxed);
        take_projection(a);
        let p = priority(PRIORITY_EDITOR);
        if call(a.ask_for, &[manager, a.camera as u64, name, &raw const p as u64]) & 1 == 0 {
            return;
        }
    } else {
        let (p, back) = (priority(PRIORITY_LET_GO), priority(PRIORITY_GIVE_BACK));
        super::reference_position::set(None);
        call(a.let_go, &[manager, name, &raw const p as u64]);
        call(a.ask_for, &[manager, HAD_VIEW.load(Ordering::Relaxed) as u64, name, &raw const back as u64]);
    }
    ON.store(on, Ordering::Relaxed);
}

/// Where the view is seen from. On the game's thread.
pub fn eye() -> Option<[f32; 3]> {
    let a = ADDRS.get()?;
    let name = [a.view.as_ptr() as u64, a.view.count_bytes() as u64 + 1];
    // SAFETY: the game's function and its live manager.
    let id = unsafe { crate::guest::call(base() + a.camera_of, &[manager(a)?, name.as_ptr() as u64]) } as u32;
    let (look_at, _) = camera(a, id)?;
    // SAFETY: checked to be readable.
    Some(unsafe { *((look_at + EYE) as *const [f32; 3]) })
}

/// sead::PerspectiveProjection: its near and far planes, its field of view up and down (radians), and its aspect.
const PROJECTION_NEAR: u64 = 0x98;
const PROJECTION_FAR: u64 = 0x9c;
const PROJECTION_FOVY: u64 = 0xa0;
const PROJECTION_ASPECT: u64 = 0xb0;

/// How the view is seen, as of the last frame.
static VIEW: std::sync::Mutex<Option<crate::editor::backend::View>> = std::sync::Mutex::new(None);

pub fn view() -> Option<crate::editor::backend::View> {
    *VIEW.lock().unwrap()
}

fn seen() -> Option<crate::editor::backend::View> {
    let (eye, ahead) = ray([0.0, 0.0])?;
    let sub = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|k| a[k] - b[k]);
    let length = |a: [f32; 3]| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    // To the right edge of the picture and to the top, a metre ahead.
    let (right, top) = (sub(ray([1.0, 0.0])?.1, ahead), sub(ray([0.0, 1.0])?.1, ahead));
    let (across, up) = (length(right), length(top));
    let (r, u) = (right.map(|v| v / across), top.map(|v| v / up));
    let axes = [r[0], r[1], r[2], u[0], u[1], u[2], -ahead[0], -ahead[1], -ahead[2]];
    (up > 0.0 && across > 0.0).then_some(crate::editor::backend::View { eye, axes, up, aspect: across / up })
}

/// The ray through a place of the view's picture (x right, y up, from -1 to 1): from where, and which way. On the game's
/// thread.
pub fn ray([x, y]: [f32; 2]) -> Option<([f32; 3], [f32; 3])> {
    let a = ADDRS.get()?;
    let name = [a.view.as_ptr() as u64, a.view.count_bytes() as u64 + 1];
    // SAFETY: the game's function and its live manager.
    let id = unsafe { crate::guest::call(base() + a.camera_of, &[manager(a)?, name.as_ptr() as u64]) } as u32;
    let (look_at, projection) = camera(a, id)?;
    // SAFETY: checked to be readable.
    let (m, from, fovy, aspect) = unsafe {
        (
            *((look_at + MATRIX) as *const [f32; 12]),
            *((look_at + EYE) as *const [f32; 3]),
            *((projection + PROJECTION_FOVY) as *const f32),
            *((projection + PROJECTION_ASPECT) as *const f32),
        )
    };
    let up = (fovy / 2.0).tan();
    let seen = [x * up * aspect, y * up, -1.0];
    // The matrix takes the world to the view: its rows are the view's axes.
    let along = [0, 1, 2].map(|k| seen[0] * m[k] + seen[1] * m[4 + k] + seen[2] * m[8 + k]);
    Some((from, along))
}

/// The view's near and far planes. On the game's thread.
pub fn depth_range() -> Option<(f32, f32)> {
    let a = ADDRS.get()?;
    let name = [a.view.as_ptr() as u64, a.view.count_bytes() as u64 + 1];
    // SAFETY: the game's function and its live manager.
    let id = unsafe { crate::guest::call(base() + a.camera_of, &[manager(a)?, name.as_ptr() as u64]) } as u32;
    let (_, projection) = camera(a, id)?;
    // SAFETY: checked to be readable.
    let (near, far) = unsafe { (*((projection + PROJECTION_NEAR) as *const f32), *((projection + PROJECTION_FAR) as *const f32)) };
    (near > 0.0 && far > near).then_some((near, far))
}

/// How far ahead of the eye a depth as the view stores it is (OpenGL's clip space: -1 at near, 1 at far, stored as 0 to 1).
pub fn distance_of(depth: f32, (near, far): (f32, f32)) -> f32 {
    let ndc = depth * 2.0 - 1.0;
    2.0 * far * near / ((far + near) - ndc * (far - near))
}

/// Moves the camera by a drag of (x right, y up). On the game's main thread.
pub fn drag(what: Drag, by: [f32; 2]) {
    let Some(a) = ADDRS.get().filter(|_| ON.load(Ordering::Relaxed)) else { return };
    if let Some((look_at, _)) = camera(a, a.camera) {
        control::drag(look_at, what, by);
        make_matrix(look_at);
    }
}

/// Between two frames: the camera goes where the controller has it.
fn update() {
    *VIEW.lock().unwrap() = if crate::editor::is_active() { seen() } else { None };
    let Some(a) = ADDRS.get().filter(|_| ON.load(Ordering::Relaxed)) else { return };
    if super::pause::loading(a.pause) {
        // What it loads is around the player.
        return set(false);
    }
    let Some((look_at, _)) = camera(a, a.camera) else {
        // It went with its actor, and the view with it.
        super::reference_position::set(None);
        return ON.store(false, Ordering::Relaxed);
    };
    // The debug camera, where it is on, is what the controller moves.
    if control::held_as() == ControlType::Fly && agl_debug_camera::state() != Some(true) {
        control::control(look_at, ControlType::Fly);
        make_matrix(look_at);
    }
}

/// The camera sees as the one whose view it takes does. Once: the game lets the lens of one without the view be.
fn take_projection(a: &Addrs) {
    let (Some((_, to)), Some((_, from))) = (camera(a, a.camera), camera(a, HAD_VIEW.load(Ordering::Relaxed))) else { return };
    // SAFETY: the game's live projections, checked to be readable, between two frames.
    unsafe {
        copy(from, to, PROJECTION_OF);
        *((to + PROJECTION_DIRTY) as *mut u8) = 1;
    }
}

unsafe fn copy(from: u64, to: u64, what: std::ops::Range<u64>) {
    std::ptr::copy_nonoverlapping((from + what.start) as *const u8, (to + what.start) as *mut u8, (what.end - what.start) as usize);
}

fn make_matrix(look_at: u64) {
    let method = read_u64(look_at).and_then(|v| read_u64(v + METHOD_MATRIX)).filter(|&m| readable_exec(m as usize));
    if let Some(method) = method {
        // SAFETY: the camera's own method.
        unsafe { crate::guest::call(method as usize, &[look_at, look_at + MATRIX]) };
    }
}
