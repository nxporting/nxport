// The map editor's debug drawer, run by the world layer's gsys::ModelScene::drawDebug: the actors it showed as primitive
// models (banc_primitive) as wire shapes through agl's DevTools, so the scene hides them, and the axes of the one
// selected, and a box around it, over everything.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::profile::engines::modulesystem::editor::banc_primitive::{self, Primitive, Shape, Vec3};
use crate::profile::engines::modulesystem::placement_mgr::PlacementMgr;
use crate::profile::engines::modulesystem::pre_actor::PreActor;
use crate::guest::memory::read_u64;
use crate::profile::libs::agl_dev_tools as dev;

/// Where a version of the game keeps what this reads (offsets), given by the game's profile.
pub struct Layout {
    /// sead::LookAtCamera: its view matrix (row-major 3x4) and position.
    pub camera_matrix: u64,
    pub camera_position: u64,
    /// sead::Projection: its matrix (4x4), kept up to date by the game before the layer draws.
    pub projection_matrix: u64,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The layout given; asked for only by what the profile set up after giving it.
fn l() -> &'static Layout {
    LAYOUT.get().expect("debug_draw: no layout given")
}

/// The world's layer (others: the inventory's 3D models, ...).
const WORLD_LAYER: &str = "Main_3D_0";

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

/// Where the game's are (main + offset).
pub struct Addrs {
    /// Static pointer to PlacementMgr.
    pub placement_mgr: usize,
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

/// Adds the drawer to the model scenes' debug drawing.
pub fn install(addrs: Addrs) {
    let _ = ADDRS.set(addrs);
    crate::profile::libs::gsys_model_scene::add_debug_drawer(crate::profile::libs::gsys_model_scene::Drawer { wants, draw });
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

/// Has the game list the spawned actors with a primitive model twice a second while they are shown, as part of its frame.
fn start_refresh() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !STARTED.swap(true, Ordering::Relaxed) {
        crate::profile::game_thread::each_frame(refresh);
    }
}

fn refresh() {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if !SHOW.load(Ordering::Relaxed) {
        return;
    }
    let mut last = LAST.lock().unwrap();
    if last.is_some_and(|t| t.elapsed() < REFRESH_EVERY) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let base = crate::guest::exec::crash_handler::get_guest_base() as u64;
    let off = ADDRS.get().map_or(0, |a| a.placement_mgr) as u64;
    let Some(mgr) = (base != 0 && off != 0).then(|| read_u64(base + off)).flatten().filter(|&m| m != 0) else { return };
    let list: Vec<(u64, u64, Arc<Primitive>)> = PlacementMgr(mgr).listed(None)
        .into_iter()
        .filter_map(|s| Some((s.pre_actor, s.hash, banc_primitive::lookup(&s.type_name)?)))
        .collect();
    // Swapped, so the old list is freed after the lock: drawing waits on it.
    let _old = std::mem::replace(&mut *SHOWN.lock().unwrap(), list);
}

const REFRESH_EVERY: std::time::Duration = std::time::Duration::from_millis(500);

/// Whether there is something to draw in the layer named `layer`: in the world's, while primitive models are shown or an
/// actor is selected in the editor.
fn wants(layer: &str) -> bool {
    layer == WORLD_LAYER && (SHOW.load(Ordering::Relaxed) || SELECTED.lock().unwrap().is_some() && crate::host::workspace::is_active())
}

unsafe fn draw(d: &crate::profile::libs::gsys_model_scene::DebugDraw) {
    let list = SHOWN.lock().unwrap();
    if SHOW.load(Ordering::Relaxed) && !list.is_empty() {
        draw_primitives(d.ctx, d.camera, d.projection, &list);
    }
    drop(list);
    if let Some((pre_actor, hash)) = SELECTED.lock().unwrap().filter(|_| crate::host::workspace::is_active()) {
        draw_axes(d.ctx, d.camera, d.projection, pre_actor, hash);
    }
}

unsafe fn draw_axes(ctx: u64, camera: u64, projection: u64, pre_actor: u64, hash: u64) {
    let placed = PreActor(pre_actor).placement(hash);
    let bounds = crate::profile::engines::modulesystem::editor::picking::selected_bounds(hash);
    if placed.is_none() && bounds.is_none() {
        return;
    }
    let view = (camera + l().camera_matrix) as *const [f32; 12];
    let proj = (projection + l().projection_matrix) as *const [f32; 16];
    if !dev::apply_line_state(ctx, true) || !dev::begin_draw_imm(ctx, view, proj) {
        return;
    }
    // A box where the one selected has no outline (metal/outline.rs): a handle, or a GPU backend without outlines.
    if let Some(b) = bounds.filter(|_| !crate::profile::engines::modulesystem::editor::picking::outlined()) {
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
    let view_mtx = *((camera + l().camera_matrix) as *const [f32; 12]);
    let eye = *((camera + l().camera_position) as *const Vec3);
    let proj = (projection + l().projection_matrix) as *const [f32; 16];
    if !dev::apply_line_state(ctx, false) {
        return;
    }
    for (pre_actor, hash, primitive) in list.iter() {
        let Some((pos, rot, scale)) = PreActor(*pre_actor).placement(*hash) else { continue };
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
