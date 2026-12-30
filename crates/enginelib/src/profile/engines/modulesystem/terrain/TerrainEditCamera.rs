// The terrain module's editor camera. The module makes an actor named TerrainEditCamera, registers it with the camera
// manager and gives it the main view while the editor is used; retail games do not have that actor, so here the module
// makes it of RECCamera, a camera actor they have that is as plain.

use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::guest::memory::read_u64;
use crate::profile::libs::agl::utility::dev_tools::{ControlType, DevTools, Drag};
use crate::profile::libs::agl::layer::renderer::Renderer;
use crate::profile::libs::sead::gfx::camera::{LookAtCamera, View};
use crate::profile::libs::sead::gfx::projection::PerspectiveProjection;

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
        crate::profile::engines::modulesystem::engine::debug::debug_camera::CAMERA.give(crate::profile::engines::modulesystem::engine::debug::debug_camera::Camera { state, set, drag, view, depth_range, eye });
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
        crate::profile::engines::modulesystem::engine::system::map_edit_pause::goes_on(*((component + l().component_actor) as *const u64));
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
fn camera(a: &At, id: u32) -> Option<(LookAtCamera, PerspectiveProjection)> {
    let entry = read_u64(manager(a)? + l().cameras + id.min(l().camera_max - 1) as u64 * l().camera_stride).filter(|&e| e != 0)?;
    let (look_at, projection) = (read_u64(entry + l().look_at)?, read_u64(entry + l().projection)?);
    let known = read_u64(look_at)? == (base() + a.look_at_camera) as u64;
    known.then_some((LookAtCamera(look_at), PerspectiveProjection(projection as usize)))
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
        unsafe { look_at.take(from) };
        HAD_VIEW.store(had, Ordering::Relaxed);
        take_projection(a);
        let p = priority(l().priority_editor);
        if call(a.ask_for, &[manager, a.camera as u64, name, &raw const p as u64]) & 1 == 0 {
            return;
        }
    } else {
        let (p, back) = (priority(l().priority_let_go), priority(l().priority_give_back));
        crate::profile::engines::modulesystem::engine::actor::load_around::set(None);
        call(a.let_go, &[manager, name, &raw const p as u64]);
        call(a.ask_for, &[manager, HAD_VIEW.load(Ordering::Relaxed) as u64, name, &raw const back as u64]);
    }
    ON.store(on, Ordering::Relaxed);
}

/// The camera that has the view. On the game's thread.
fn viewing() -> Option<(LookAtCamera, PerspectiveProjection)> {
    let a = AT.get()?;
    let name = [a.view.as_ptr() as u64, a.view.count_bytes() as u64 + 1];
    // SAFETY: the game's function and its live manager.
    let id = unsafe { crate::guest::call(base() + a.camera_of, &[manager(a)?, name.as_ptr() as u64]) } as u32;
    camera(a, id)
}

/// Where the view is seen from. On the game's thread.
pub fn eye() -> Option<[f32; 3]> {
    viewing()?.0.eye()
}

/// How the view is seen, as of the last frame.
static VIEW: std::sync::Mutex<Option<View>> = std::sync::Mutex::new(None);

pub fn view() -> Option<View> {
    *VIEW.lock().unwrap()
}

fn seen() -> Option<View> {
    let (look_at, projection) = viewing()?;
    View::of(look_at, projection)
}

/// The view's near and far planes. On the game's thread.
pub fn depth_range() -> Option<(f32, f32)> {
    viewing()?.1.near_far()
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
        DevTools::drag_camera(look_at.0, what, by);
        // SAFETY: the game's live camera, on the thread that runs it.
        unsafe { look_at.update_matrix() };
    }
}

/// Between two frames: the camera goes where the controller has it.
fn update() {
    *VIEW.lock().unwrap() = if crate::host::workspace::is_active() { seen() } else { None };
    let Some(a) = AT.get().filter(|_| ON.load(Ordering::Relaxed)) else { return };
    if crate::profile::engines::modulesystem::engine::system::map_edit_pause::game_goes_elsewhere() {
        // What it loads is around the player.
        return set(false);
    }
    let Some((look_at, projection)) = camera(a, a.camera) else {
        // It went with its actor, and the view with it.
        crate::profile::engines::modulesystem::engine::actor::load_around::set(None);
        return ON.store(false, Ordering::Relaxed);
    };
    fit(a, projection);
    // The debug camera, where it is on, is what the controller moves.
    if DevTools::held_as() == ControlType::Fly && Renderer::instance().and_then(|r| r.debug_camera_state()) != Some(true) {
        DevTools::control_camera(look_at.0, ControlType::Fly);
        // SAFETY: the game's live camera, between two frames.
        unsafe { look_at.update_matrix() };
    }
}

/// The camera sees as the one whose view it takes does. Once: the game lets the lens of one without the view be.
fn take_projection(a: &At) {
    let (Some((_, to)), Some((_, from))) = (camera(a, a.camera), camera(a, HAD_VIEW.load(Ordering::Relaxed))) else { return };
    // SAFETY: the game's live projections, between two frames.
    unsafe { to.take(from) };
    *FOVY.lock().unwrap() = (a.camera_fovy)(from.0);
    fit(a, to);
}

/// The game does not update this camera's lens: it follows the screen's shape here.
fn fit(a: &At, projection: PerspectiveProjection) {
    if let Some(fovy) = *FOVY.lock().unwrap() {
        // SAFETY: the game's live projection, between two frames.
        unsafe { (a.fit_camera)(projection.0, fovy) };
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
    /// A terrain component's actor, and its scene.
    pub component_actor: u64,
    pub component_scene: u64,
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
