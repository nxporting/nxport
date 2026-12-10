// The modules' debug drawing. ModuleSystem's module manager draws into every 3D layer at render steps 4 (Opa) and 5
// (Xlu) through module virtuals +0xa0 / +0xa8, and into the 2D layers through +0x88; retail builds keep the calls and
// empty the bodies. The Actor module's Opa draw is filled in again here: the actors the map editor showed as primitive
// models (banc_primitive) are drawn as wire shapes through agl's DevTools into the world's layer, with the world's
// depth, so the scene hides them.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::banc_primitive::{self, Primitive, Shape, Vec3};
use super::pre_actor;
use crate::editor::{read_cstr, read_u64};
use crate::profile::libs::agl_dev_tools as dev;

/// agl::lyr::RenderInfo fields.
const INFO_LAYER: u64 = 0x28;
const INFO_CAMERA: u64 = 0x38;
const INFO_PROJECTION: u64 = 0x40;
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
/// Segments of a drawn circle.
const CIRCLE: usize = 24;

const RET: u32 = 0xd65f_03c0;
const B: u32 = 0x1400_0000;

static SHOW: AtomicBool = AtomicBool::new(false);
/// main + offset of the static pointer to PreActorMgr.
static PRE_ACTOR_MGR: AtomicUsize = AtomicUsize::new(0);
/// The spawned PreActors whose types have a primitive model, refreshed off the render thread.
static SHOWN: Mutex<Vec<(u64, Arc<Primitive>)>> = Mutex::new(Vec::new());

/// Fills in the Actor module's empty Opa draw at main+`site`; `pre_actor_mgr` is main + offset of the static pointer to
/// PreActorMgr.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace, site: usize, pre_actor_mgr: usize) {
    PRE_ACTOR_MGR.store(pre_actor_mgr, Ordering::Relaxed);
    if let Err(e) = crate::profile::games::totk::frame_time::replace_with_call(
        base,
        mem_space,
        site,
        &[RET],
        vec![B],
        0,
        crate::hle!(actor_draw_3d(_, _)),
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

/// Lists the spawned actors with a primitive model twice a second while they are shown. Reading an actor type's pack
/// the first time is a file read: kept off the game's threads.
fn start_refresh() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let spawn = std::thread::Builder::new().name("editor-primitives".into()).spawn(|| loop {
        if SHOW.load(Ordering::Relaxed) {
            let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
            let off = PRE_ACTOR_MGR.load(Ordering::Relaxed) as u64;
            let mgr = (base != 0 && off != 0).then(|| read_u64(base + off)).flatten().filter(|&m| m != 0);
            let list: Vec<(u64, Arc<Primitive>)> = mgr
                .map(pre_actor::spawned)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|s| Some((s.pre_actor, banc_primitive::lookup(&s.type_name)?)))
                .collect();
            *SHOWN.lock().unwrap() = list;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    });
    if let Err(e) = spawn {
        println!("[!] Debug drawing: {e}");
    }
}

/// The Actor module's Opa debug draw: (module, &RenderInfo*).
pub unsafe extern "C" fn actor_draw_3d(_module: u64, arg: u64) {
    if !SHOW.load(Ordering::Relaxed) {
        return;
    }
    let Some(info) = read_u64(arg) else { return };
    let layer = read_u64(info + INFO_LAYER).unwrap_or(0);
    if read_u64(layer + LAYER_NAME).and_then(|p| read_cstr(p, 32)).as_deref() != Some(WORLD_LAYER) {
        return;
    }
    let (Some(ctx), Some(camera), Some(projection)) =
        (read_u64(info + INFO_DRAW_CONTEXT), read_u64(info + INFO_CAMERA), read_u64(info + INFO_PROJECTION))
    else {
        return;
    };
    if ctx == 0 || camera == 0 || projection == 0 {
        return;
    }
    // The refresh thread holds the list only to replace it: never wait for it here.
    let Ok(list) = SHOWN.try_lock() else { return };
    if list.is_empty() {
        return;
    }
    let view = *((camera + CAMERA_MATRIX) as *const [f32; 12]);
    let eye = *((camera + CAMERA_POSITION) as *const Vec3);
    let proj = (projection + PROJECTION_MATRIX) as *const [f32; 16];
    if !dev::apply_line_state(ctx) {
        return;
    }
    for (pre_actor, primitive) in list.iter() {
        let Some((pos, rot, scale)) = pre_actor::placement(*pre_actor) else { continue };
        let d = [pos[0] - eye[0], pos[1] - eye[1], pos[2] - eye[2]];
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > DRAW_DISTANCE * DRAW_DISTANCE {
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
        let model_view = mul34(&view, &world);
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
