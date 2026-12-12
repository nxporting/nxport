// The scene's debug drawing. gsys draws every 3D layer's model scene in render steps; in the DebugInfo step (after the
// scene's lighting, sky and translucent passes) it calls gsys::ModelScene::drawDebug, whose body retail builds leave
// empty. In development builds it bound the view's default frame buffer and ran the scene's debug drawers. It is filled
// in again here: the view's buffer (colour and depth) is bound as gsys binds it, then the actors the map editor showed as
// primitive models (banc_primitive) are drawn as wire shapes through agl's DevTools, so the scene hides them, and the
// axes of the one selected in the editor, and a box around it, over everything.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::banc_primitive::{self, Primitive, Shape, Vec3};
use super::pre_actor;
use crate::editor::{read_cstr, read_u64};
use crate::profile::libs::agl_dev_tools as dev;

/// agl::lyr::RenderInfo fields.
const INFO_LAYER: u64 = 0x28;
const INFO_CAMERA: u64 = 0x38;
const INFO_PROJECTION: u64 = 0x40;
const INFO_VIEWPORT: u64 = 0x48;
const INFO_DRAW_CONTEXT: u64 = 0x58;
/// agl::lyr::Layer: pointer to its name.
const LAYER_NAME: u64 = 0xe0;
/// The world's layer (others: the inventory's 3D models, ...).
const WORLD_LAYER: &str = "Main_3D_0";
/// sead::LookAtCamera: its view matrix (row-major 3x4) and position.
const CAMERA_MATRIX: u64 = 0x8;
const CAMERA_POSITION: u64 = 0x38;
/// sead::Projection: its matrix (4x4), kept up to date by the game before the layer draws.
const PROJECTION_MATRIX: u64 = 0xc;

/// How far from the camera primitive models are drawn.
const DRAW_DISTANCE: f32 = 200.0;
const COLOR: dev::Color = [0.2, 0.9, 1.0, 1.0];
const LINE_WIDTH: f32 = 1.5;
/// The selected actor's axes.
const AXIS_LENGTH: f32 = 2.0;
const AXIS_WIDTH: f32 = 3.0;
/// And its box.
const SELECTED_COLOR: dev::Color = [1.0, 0.75, 0.1, 1.0];
const SELECTED_WIDTH: f32 = 2.5;
/// Segments of a drawn circle.
const CIRCLE: usize = 24;

/// gsys::ModelScene: its views' render contexts (count, array of RENDER_CONTEXT_SIZE-byte contexts).
const SCENE_RENDER_CONTEXT_COUNT: u64 = 0x1a0;
const SCENE_RENDER_CONTEXTS: u64 = 0x1a8;
const RENDER_CONTEXT_SIZE: u64 = 0x19f0;
/// gsys::ModelRenderContext: whether it is enabled (byte), its default frame buffer (an agl::RenderBuffer).
const CONTEXT_ENABLED: u64 = 0x648;
const CONTEXT_FRAME_BUFFER: u64 = 0x540;
/// agl::RenderBuffer's virtual bind(DrawContext*).
const RENDER_BUFFER_BIND: u64 = 0x48;

const RET: u32 = 0xd65f_03c0;
const B: u32 = 0x1400_0000;

/// Where the game's functions are (main + offset).
pub struct Addrs {
    /// gsys::ModelScene::drawDebug(scene, RenderInfo*, view), empty in retail.
    pub draw_debug: usize,
    /// sead::Viewport::apply(viewport, DrawContext*, frame buffer).
    pub viewport_apply: usize,
    /// The barrier after rendering into a frame buffer's targets: (frame buffer, DrawContext*).
    pub barrier_targets: usize,
    /// Static pointer to PreActorMgr.
    pub pre_actor_mgr: usize,
}

static ADDRS: std::sync::OnceLock<Addrs> = std::sync::OnceLock::new();
static SHOW: AtomicBool = AtomicBool::new(false);
/// The spawned PreActors (with their hashes) whose types have a primitive model, refreshed off the render thread.
static SHOWN: Mutex<Vec<(u64, u64, Arc<Primitive>)>> = Mutex::new(Vec::new());

/// The selected PreActor and its hash.
static SELECTED: Mutex<Option<(u64, u64)>> = Mutex::new(None);

pub fn selected() -> Option<(u64, u64)> {
    *SELECTED.lock().unwrap()
}

/// Marks the PreActor `selected` (and its hash) with its axes and box while the editor has focus.
pub fn select(selected: Option<(u64, u64)>) {
    *SELECTED.lock().unwrap() = selected;
}

/// Fills in gsys::ModelScene::drawDebug.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, addrs: Addrs) {
    let site = addrs.draw_debug;
    let _ = ADDRS.set(addrs);
    if let Err(e) = crate::guest::hook::replace_with_call(
        base,
        mem_space,
        site,
        &[RET],
        vec![B],
        0,
        crate::hle!(draw_debug(_, _, _)),
    ) {
        println!("[!] Debug drawing: main+{site:#x}: {e}");
    }
}

/// Whether primitive models are drawn.
pub fn shown() -> bool {
    SHOW.load(Ordering::Relaxed)
}

/// Shows or hides the primitive models.
pub fn show(on: bool) {
    if on && !SHOW.swap(true, Ordering::Relaxed) {
        start_refresh();
    }
    SHOW.store(on, Ordering::Relaxed);
}

/// Has the game list the spawned actors twice a second while those with a primitive model are shown. Reading an actor
/// type's pack the first time is a file read: kept off the game's threads.
fn start_refresh() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let spawn = std::thread::Builder::new().name("editor-primitives".into()).spawn(|| loop {
        if SHOW.load(Ordering::Relaxed) {
            let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
            let off = ADDRS.get().map_or(0, |a| a.pre_actor_mgr) as u64;
            let mgr = (base != 0 && off != 0).then(|| read_u64(base + off)).flatten().filter(|&m| m != 0);
            let (to, from) = std::sync::mpsc::channel();
            crate::editor::game_thread::post(move || {
                let _ = to.send(mgr.map(pre_actor::spawned).unwrap_or_default());
            });
            // The game's answer, or nothing once it runs no more.
            let Ok(spawned) = from.recv() else { return };
            let list: Vec<(u64, u64, Arc<Primitive>)> = spawned
                .into_iter()
                .filter_map(|s| Some((s.pre_actor, s.hash, banc_primitive::lookup(&s.type_name)?)))
                .collect();
            // Swapped, so the old list is freed after the lock: drawing waits on it.
            let _old = std::mem::replace(&mut *SHOWN.lock().unwrap(), list);
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    });
    if let Err(e) = spawn {
        println!("[!] Debug drawing: {e}");
    }
}

/// gsys::ModelScene::drawDebug(scene, RenderInfo*, view): in the world's layer, binds the view's frame buffer as
/// gsys::ModelRenderContext::bindDefaultFrameBuffer does (the buffer's bind, then the step's viewport), then draws.
pub unsafe extern "C" fn draw_debug(scene: u64, info: u64, view: u32) {
    let show = SHOW.load(Ordering::Relaxed);
    let selected = SELECTED.lock().unwrap().filter(|_| crate::editor::is_active());
    if !show && selected.is_none() {
        return;
    }
    let Some(a) = ADDRS.get() else { return };
    let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
    let layer = read_u64(info + INFO_LAYER).unwrap_or(0);
    if read_u64(layer + LAYER_NAME).and_then(|p| read_cstr(p, 32)).as_deref() != Some(WORLD_LAYER) {
        return;
    }
    let (Some(ctx), Some(camera), Some(projection), Some(viewport)) = (
        read_u64(info + INFO_DRAW_CONTEXT),
        read_u64(info + INFO_CAMERA),
        read_u64(info + INFO_PROJECTION),
        read_u64(info + INFO_VIEWPORT),
    ) else {
        return;
    };
    if ctx == 0 || camera == 0 || projection == 0 || viewport == 0 {
        return;
    }
    if view >= crate::editor::read_u32(scene + SCENE_RENDER_CONTEXT_COUNT).unwrap_or(0) {
        return;
    }
    let Some(contexts) = read_u64(scene + SCENE_RENDER_CONTEXTS) else { return };
    let context = contexts + view as u64 * RENDER_CONTEXT_SIZE;
    if crate::editor::read_u32(context + CONTEXT_ENABLED).unwrap_or(0) & 0xff == 0 {
        return;
    }
    let Some(fb) = read_u64(context + CONTEXT_FRAME_BUFFER).filter(|&b| b != 0) else { return };
    let Some(bind) = read_u64(fb).and_then(|vt| read_u64(vt + RENDER_BUFFER_BIND)) else { return };
    let list = SHOWN.lock().unwrap();
    let list = if show { &list[..] } else { &[] };
    if list.is_empty() && selected.is_none() {
        return;
    }
    crate::guest::call(bind as usize, &[fb, ctx]);
    crate::guest::call(base as usize + a.viewport_apply, &[viewport, ctx, fb]);
    if !list.is_empty() {
        draw_primitives(ctx, camera, projection, list);
    }
    if let Some((pre_actor, hash)) = selected {
        draw_axes(ctx, camera, projection, pre_actor, hash);
    }
    // The final image step samples the buffer.
    crate::guest::call(base as usize + a.barrier_targets, &[fb, ctx]);
}

unsafe fn draw_axes(ctx: u64, camera: u64, projection: u64, pre_actor: u64, hash: u64) {
    let placed = pre_actor::placement(pre_actor, hash);
    let bounds = super::picking::selected_bounds(hash);
    if placed.is_none() && bounds.is_none() {
        return;
    }
    let view = (camera + CAMERA_MATRIX) as *const [f32; 12];
    let proj = (projection + PROJECTION_MATRIX) as *const [f32; 16];
    if !dev::apply_line_state(ctx, true) || !dev::begin_draw_imm(ctx, view, proj) {
        return;
    }
    // A box where the one selected has no outline (metal/outline.rs): a handle, or a backend without outlines.
    if let Some(b) = bounds.filter(|_| !super::picking::outlined()) {
        dev::draw_bound_box_imm(ctx, &b.min, &b.max, &SELECTED_COLOR, SELECTED_WIDTH);
    }
    let Some((pos, rot, _)) = placed else { return };
    let mut world = [0.0f32; 12];
    for r in 0..3 {
        world[r * 4..r * 4 + 3].copy_from_slice(&rot[r * 3..r * 3 + 3]);
        world[r * 4 + 3] = pos[r];
    }
    dev::draw_axis_imm(ctx, &world, AXIS_LENGTH, AXIS_WIDTH, 1.0);
}

unsafe fn draw_primitives(ctx: u64, camera: u64, projection: u64, list: &[(u64, u64, Arc<Primitive>)]) {
    let view_mtx = *((camera + CAMERA_MATRIX) as *const [f32; 12]);
    let eye = *((camera + CAMERA_POSITION) as *const Vec3);
    let proj = (projection + PROJECTION_MATRIX) as *const [f32; 16];
    if !dev::apply_line_state(ctx, false) {
        return;
    }
    for (pre_actor, hash, primitive) in list.iter() {
        let Some((pos, rot, scale)) = pre_actor::placement(*pre_actor, *hash) else { continue };
        let d = [pos[0] - eye[0], pos[1] - eye[1], pos[2] - eye[2]];
        if !(d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= DRAW_DISTANCE * DRAW_DISTANCE) {
            continue;
        }
        // The actor's local space seen from the camera: view * (translate * rotate * scale).
        let mut world = [0.0f32; 12];
        for r in 0..3 {
            for c in 0..3 {
                world[r * 4 + c] = rot[r * 3 + c] * scale[c];
            }
            world[r * 4 + 3] = pos[r];
        }
        let model_view = mul34(&view_mtx, &world);
        if !dev::begin_draw_imm(ctx, &model_view, proj) {
            return;
        }
        for shape in &primitive.shapes {
            draw_shape(ctx, shape);
        }
    }
}

/// a * b for row-major 3x4 affine matrices.
fn mul34(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] {
    let mut m = [0.0f32; 12];
    for r in 0..3 {
        for c in 0..4 {
            m[r * 4 + c] = (0..3).map(|k| a[r * 4 + k] * b[k * 4 + c]).sum::<f32>() + if c == 3 { a[r * 4 + 3] } else { 0.0 };
        }
    }
    m
}

unsafe fn draw_shape(ctx: u64, shape: &Shape) {
    match *shape {
        Shape::Box { min, max } => dev::draw_bound_box_imm(ctx, &min, &max, &COLOR, LINE_WIDTH),
        Shape::Sphere { center, radius } => {
            for (u, v) in [([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0])] {
                circle(ctx, center, u, v, radius, 0.0, std::f32::consts::TAU);
            }
        }
        Shape::Cylinder { a, b, radius } | Shape::Capsule { a, b, radius } => {
            let (u, v) = perpendicular(sub(b, a));
            for c in [a, b] {
                circle(ctx, c, u, v, radius, 0.0, std::f32::consts::TAU);
            }
            for k in 0..4 {
                let t = k as f32 * std::f32::consts::FRAC_PI_2;
                let off = add(scale(u, radius * t.cos()), scale(v, radius * t.sin()));
                dev::draw_line_imm(ctx, &add(a, off), &add(b, off), &COLOR, LINE_WIDTH);
            }
            if let Shape::Capsule { .. } = shape {
                // The half-spheres: two arcs over each end.
                let axis = normalize(sub(b, a));
                for (c, dir) in [(b, axis), (a, scale(axis, -1.0))] {
                    for side in [u, v] {
                        circle(ctx, c, side, dir, radius, 0.0, std::f32::consts::PI);
                    }
                }
            }
        }
    }
}

/// An arc of radius `r` around `c` in the plane of unit vectors `u`, `v`, from angle `from` to `to`.
unsafe fn circle(ctx: u64, c: Vec3, u: Vec3, v: Vec3, r: f32, from: f32, to: f32) {
    let at = |t: f32| add(c, add(scale(u, r * t.cos()), scale(v, r * t.sin())));
    let mut prev = at(from);
    for i in 1..=CIRCLE {
        let next = at(from + (to - from) * i as f32 / CIRCLE as f32);
        dev::draw_line_imm(ctx, &prev, &next, &COLOR, LINE_WIDTH);
        prev = next;
    }
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn normalize(a: Vec3) -> Vec3 {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if l > 0.0 { scale(a, 1.0 / l) } else { [0.0, 1.0, 0.0] }
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Two unit vectors perpendicular to `axis` and to each other.
fn perpendicular(axis: Vec3) -> (Vec3, Vec3) {
    let n = normalize(axis);
    let other = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let u = normalize(cross(n, other));
    (u, cross(n, u))
}
