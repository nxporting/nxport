// The terrain module's editor camera. The module makes an actor named TerrainEditCamera, registers it with the camera
// manager and gives it the main view while the editor is used; retail games do not have that actor, so here the module
// makes it of RECCamera, a camera actor they have that is as plain.

use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::guest::memory::{read_u64, readable_exec};
use crate::profile::libs::agl::utl::dev_tools::{ControlType, DevTools, Drag};
use crate::profile::libs::agl::lyr::renderer::Renderer;

/// The actor retail games lack, and the one they have.
const ACTOR: &CStr = c"TerrainEditCamera";
const ACTOR_HAD: &CStr = c"RECCamera";

/// Whether the camera has the view, and the camera that had it.
static ON: AtomicBool = AtomicBool::new(false);
static HAD_VIEW: AtomicU32 = AtomicU32::new(0);
/// The field of view (radians) the camera took over from one that takes the screen's shape.
static FOVY: std::sync::Mutex<Option<f32>> = std::sync::Mutex::new(None);

// Hooks: the terrain module makes its camera of RECCamera (the actor's name in its code), and a terrain
// component's check of whether its scene is edited answers yes for every scene while the camera has the view.

/// Sets this up for the game, before its code runs.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: At) {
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
    if AT.give(addrs) {
        crate::profile::engines::modulesystem::editor::camera::CAMERA.give(crate::profile::engines::modulesystem::editor::camera::Camera { state, set, drag, view, depth_range, eye });
        crate::profile::game_thread::between_frames(update);
    }
}

/// A terrain component's scene, where it is edited: all of them are while the camera has the view; and their actors go on
/// loading it while the world stands still. A workaround: the terrain module's editor sets the scene's two edit flags
/// (+0x948 bits 4 and 5) for this, but set in retail they make the terrain grid's update fail, so the question is answered
/// here in their place.
#[cfg(nx_runtime)]
unsafe extern "C" fn edited(component: u64) -> u64 {
    let scene = *((component + l().component_scene) as *const u64);
    if crate::host::workspace::is_active() {
        crate::profile::engines::modulesystem::editor::freeze::goes_on(*((component + l().component_actor) as *const u64));
    }
    if ON.load(Ordering::Relaxed) {
        scene
    } else {
        !scene
    }
}

fn base() -> usize {
    crate::guest::loader::main_base()
}

fn manager(a: &At) -> Option<u64> {
    read_u64((base() + a.manager) as u64).and_then(read_u64).filter(|&m| m != 0)
}

/// A registered camera's sead::LookAtCamera and projection.
fn camera(a: &At, id: u32) -> Option<(u64, u64)> {
    let entry = read_u64(manager(a)? + l().cameras + id.min(l().camera_max - 1) as u64 * l().camera_stride).filter(|&e| e != 0)?;
    let (look_at, projection) = (read_u64(entry + l().look_at)?, read_u64(entry + l().projection)?);
    let known = read_u64(look_at)? == (base() + a.look_at_camera) as u64;
    known.then_some((look_at, projection))
}

/// Whether the camera has the view; None where there is none.
pub fn state() -> Option<bool> {
    let a = AT.get()?;
    camera(a, a.camera)?;
    Some(ON.load(Ordering::Relaxed))
}

/// Gives the camera the view, from where the one is that has it; or gives that the view back. On the game's main thread.
pub fn set(on: bool) {
    let Some(a) = AT.get() else { return };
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
        // SAFETY: the game's live cameras (their class checked), on the thread that runs them.
        unsafe {
            copy(from, look_at, l().place.clone());
            copy(from, look_at, l().place_f64.clone());
        }
        make_matrix(look_at);
        HAD_VIEW.store(had, Ordering::Relaxed);
        take_projection(a);
        let p = priority(l().priority_editor);
        if call(a.ask_for, &[manager, a.camera as u64, name, &raw const p as u64]) & 1 == 0 {
            return;
        }
    } else {
        let (p, back) = (priority(l().priority_let_go), priority(l().priority_give_back));
        crate::profile::engines::modulesystem::editor::load_around::set(None);
        call(a.let_go, &[manager, name, &raw const p as u64]);
        call(a.ask_for, &[manager, HAD_VIEW.load(Ordering::Relaxed) as u64, name, &raw const back as u64]);
    }
    ON.store(on, Ordering::Relaxed);
}

/// Where the view is seen from. On the game's thread.
pub fn eye() -> Option<[f32; 3]> {
    let a = AT.get()?;
    let name = [a.view.as_ptr() as u64, a.view.count_bytes() as u64 + 1];
    // SAFETY: the game's function and its live manager.
    let id = unsafe { crate::guest::call(base() + a.camera_of, &[manager(a)?, name.as_ptr() as u64]) } as u32;
    let (look_at, _) = camera(a, id)?;
    // SAFETY: the game's live camera (its class checked).
    Some(unsafe { *((look_at + l().eye) as *const [f32; 3]) })
}

/// How the view is seen, as of the last frame.
static VIEW: std::sync::Mutex<Option<crate::profile::engines::modulesystem::editor::objects::View>> = std::sync::Mutex::new(None);

pub fn view() -> Option<crate::profile::engines::modulesystem::editor::objects::View> {
    *VIEW.lock().unwrap()
}

fn seen() -> Option<crate::profile::engines::modulesystem::editor::objects::View> {
    let (eye, ahead) = ray([0.0, 0.0])?;
    let sub = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|k| a[k] - b[k]);
    let length = |a: [f32; 3]| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    // To the right edge of the picture and to the top, a metre ahead.
    let (right, top) = (sub(ray([1.0, 0.0])?.1, ahead), sub(ray([0.0, 1.0])?.1, ahead));
    let (across, up) = (length(right), length(top));
    let (r, u) = (right.map(|v| v / across), top.map(|v| v / up));
    let axes = [r[0], r[1], r[2], u[0], u[1], u[2], -ahead[0], -ahead[1], -ahead[2]];
    (up > 0.0 && across > 0.0).then_some(crate::profile::engines::modulesystem::editor::objects::View { eye, axes, up, aspect: across / up })
}

/// The ray through a place of the view's picture (x right, y up, from -1 to 1): from where, and which way. On the game's
/// thread.
pub fn ray([x, y]: [f32; 2]) -> Option<([f32; 3], [f32; 3])> {
    let a = AT.get()?;
    let name = [a.view.as_ptr() as u64, a.view.count_bytes() as u64 + 1];
    // SAFETY: the game's function and its live manager.
    let id = unsafe { crate::guest::call(base() + a.camera_of, &[manager(a)?, name.as_ptr() as u64]) } as u32;
    let (look_at, projection) = camera(a, id)?;
    // SAFETY: the game's live camera (its class checked).
    let (m, from, fovy, aspect) = unsafe {
        (
            *((look_at + l().matrix) as *const [f32; 12]),
            *((look_at + l().eye) as *const [f32; 3]),
            *((projection + l().projection_fovy) as *const f32),
            *((projection + l().projection_aspect) as *const f32),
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
    let a = AT.get()?;
    let name = [a.view.as_ptr() as u64, a.view.count_bytes() as u64 + 1];
    // SAFETY: the game's function and its live manager.
    let id = unsafe { crate::guest::call(base() + a.camera_of, &[manager(a)?, name.as_ptr() as u64]) } as u32;
    let (_, projection) = camera(a, id)?;
    // SAFETY: the game's live camera (its class checked).
    let (near, far) = unsafe { (*((projection + l().projection_near) as *const f32), *((projection + l().projection_far) as *const f32)) };
    (near > 0.0 && far > near).then_some((near, far))
}

/// How far ahead of the eye a depth as the view stores it is (OpenGL's clip space: -1 at near, 1 at far, stored as 0 to 1).
pub fn distance_of(depth: f32, (near, far): (f32, f32)) -> f32 {
    let ndc = depth * 2.0 - 1.0;
    2.0 * far * near / ((far + near) - ndc * (far - near))
}

/// Moves the camera by a drag of (x right, y up). On the game's main thread.
pub fn drag(what: Drag, by: [f32; 2]) {
    let Some(a) = AT.get().filter(|_| ON.load(Ordering::Relaxed)) else { return };
    if let Some((look_at, _)) = camera(a, a.camera) {
        DevTools::drag_camera(look_at, what, by);
        make_matrix(look_at);
    }
}

/// Between two frames: the camera goes where the controller has it.
fn update() {
    *VIEW.lock().unwrap() = if crate::host::workspace::is_active() { seen() } else { None };
    let Some(a) = AT.get().filter(|_| ON.load(Ordering::Relaxed)) else { return };
    if crate::profile::engines::modulesystem::editor::freeze::game_goes_elsewhere() {
        // What it loads is around the player.
        return set(false);
    }
    let Some((look_at, projection)) = camera(a, a.camera) else {
        // It went with its actor, and the view with it.
        crate::profile::engines::modulesystem::editor::load_around::set(None);
        return ON.store(false, Ordering::Relaxed);
    };
    fit(a, projection);
    // The debug camera, where it is on, is what the controller moves.
    if DevTools::held_as() == ControlType::Fly && Renderer::instance().and_then(|r| r.debug_camera_state()) != Some(true) {
        DevTools::control_camera(look_at, ControlType::Fly);
        make_matrix(look_at);
    }
}

/// The camera sees as the one whose view it takes does. Once: the game lets the lens of one without the view be.
fn take_projection(a: &At) {
    let (Some((_, to)), Some((_, from))) = (camera(a, a.camera), camera(a, HAD_VIEW.load(Ordering::Relaxed))) else { return };
    // SAFETY: the game's live projections, between two frames.
    unsafe {
        copy(from, to, l().projection_of.clone());
        *((to + l().projection_dirty) as *mut u8) = 1;
    }
    *FOVY.lock().unwrap() = (a.camera_fovy)(from as usize);
    fit(a, to);
}

/// The game does not update this camera's lens: it follows the screen's shape here.
fn fit(a: &At, projection: u64) {
    if let Some(fovy) = *FOVY.lock().unwrap() {
        // SAFETY: the game's live projection, between two frames.
        unsafe { (a.fit_camera)(projection as usize, fovy) };
    }
}

unsafe fn copy(from: u64, to: u64, what: std::ops::Range<u64>) {
    std::ptr::copy_nonoverlapping((from + what.start) as *const u8, (to + what.start) as *mut u8, (what.end - what.start) as usize);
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
    /// The manager's priorities: the editor's, and those the view is let go of and given back at.
    pub priority_editor: u64,
    pub priority_let_go: u64,
    pub priority_give_back: u64,
    /// The manager's cameras: each one's sead::LookAtCamera and projection.
    pub cameras: u64,
    pub camera_stride: u64,
    pub camera_max: u32,
    pub look_at: u64,
    pub projection: u64,
    /// sead::LookAtCamera: its matrix, where it is and looks and which way is up, the first two again as doubles; and the
    /// method that makes the matrix of them.
    pub matrix: u64,
    pub method_matrix: u64,
    pub eye: u64,
    /// sead::PerspectiveProjection: that its matrix is to be made again; and near to offset, what it is made of.
    pub projection_dirty: u64,
    /// A terrain component's actor, and its scene.
    pub component_actor: u64,
    pub component_scene: u64,
    /// sead::PerspectiveProjection: its near and far planes, its field of view up and down (radians), and its aspect.
    pub projection_near: u64,
    pub projection_far: u64,
    pub projection_fovy: u64,
    pub projection_aspect: u64,
    /// sead::LookAtCamera: where it is, looks and which way is up (floats), and the first two again (doubles), copied from
    /// the camera it takes over; sead::PerspectiveProjection: what it is made of, copied likewise.
    pub place: std::ops::Range<u64>,
    pub place_f64: std::ops::Range<u64>,
    pub projection_of: std::ops::Range<u64>,
    /// The fovy the game gave the camera of a projection, where it takes the screen's shape; and a projection given the
    /// screen's shape with such a fovy (radians).
    pub camera_fovy: fn(usize) -> Option<f32>,
    pub fit_camera: unsafe fn(usize, f32),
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
    /// The camera the module registers, and the view it takes over.
    pub camera: u32,
    pub view: &'static CStr,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();

fn l() -> &'static At {
    AT.get().expect("terrain_edit_camera: not given")
}
