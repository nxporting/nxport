// Debug drawing: the map editor's debug drawer, run by the world layer's gsys::ModelScene::drawDebug. The actors it showed
// as primitive models (banc_primitive) as wire shapes through agl's DevTools, so the scene hides them, the rails of the map
// files it shows (the one selected over everything), and the axes of the actor selected, and a box around it, over
// everything.

use std::sync::atomic::{AtomicBool, Ordering};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use crate::profile::libs::sead::hostio::{Context, PropertyEvent, Reflexible};
use crate::profile::engines::modulesystem::engine::physics::physics_draw;
use crate::profile::engines::modulesystem::engine::banc::banc_primitive::{self, Primitive, Shape, Vec3};
use crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor;
use crate::profile::libs::agl::utl::dev_tools::{self as dev, DevTools};

/// How far from the camera primitive models (and collision) are drawn.
pub const DRAW_DISTANCE: f32 = 200.0;
const COLOR: dev::Color = [0.7, 0.7, 0.7, 1.0];
/// How near an edge a click selects its box (boxes are selected by their edges), in pixels of the picture.
pub const LINE_WIDTH: f32 = 5.0;
/// The selected actor's axes.
const AXIS_LENGTH: f32 = 2.0;
/// And its box.
const SELECTED_COLOR: dev::Color = [1.0, 0.75, 0.1, 1.0];
/// A rail point's handle, and the size of the mark at its outgoing end.
const HANDLE_COLOR: dev::Color = [0.3, 0.8, 1.0, 1.0];
const HANDLE_TIP: f32 = 0.5;

/// Shapes' edges, rails and axes are drawn as wide as the selection outline: its width in the picture shown, in pixels of
/// the scene they are drawn into.
fn width() -> f32 {
    let scene = super::main_view::viewport().map(|(_, _, w, _)| w as f32);
    match (scene, crate::gpu::picture_width()) {
        (Some(scene), Some(picture)) if scene > 0.0 => crate::gpu::outline_width() * scene / picture as f32,
        _ => crate::gpu::outline_width(),
    }
}
/// Segments of a drawn circle, and of a bent piece of a rail.
const CIRCLE: usize = 24;

/// A rail the editor shows: its curve's pieces in the world (point, handle, handle, point), and whether it is selected.
pub struct DrawnRail {
    pub pieces: Vec<[Vec3; 4]>,
    pub selected: bool,
    /// Its points, where the scene may hide them (the selected rail's are drawn over everything, by the editor's UI).
    pub points: Vec<Vec3>,
    /// The selected point's handle: the point and the handle's two ends.
    pub handle: Option<[Vec3; 3]>,
}

static RAILS: Mutex<Vec<DrawnRail>> = Mutex::new(Vec::new());

/// The rails drawn while the editor has focus. Each rail's curve is made into a retained mesh (physics_draw's line sets)
/// when it first shows or changes, not every frame.
pub fn show_rails(rails: Vec<DrawnRail>) {
    use std::hash::{Hash, Hasher};
    let hashes: Vec<u64> = rails
        .iter()
        .map(|r| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            r.selected.hash(&mut h);
            for p in &r.pieces {
                p.iter().flatten().map(|v| v.to_bits()).for_each(|b| b.hash(&mut h));
            }
            h.finish()
        })
        .collect();
    let mut made = RAIL_HASHES.lock().unwrap();
    let mut sets: Vec<(usize, Vec<(Vec3, Vec3)>, bool)> = Vec::new();
    for (i, (r, h)) in rails.iter().zip(&hashes).enumerate() {
        if made.get(i) == Some(h) {
            continue;
        }
        let mut points: Vec<Vec3> = Vec::new();
        for &[a, b, c, e] in &r.pieces {
            // Straight where it has no handles.
            let steps = if b == a && c == e { 1 } else { CIRCLE };
            let at = |t: f32| -> Vec3 {
                let u = 1.0 - t;
                std::array::from_fn(|k| u * u * u * a[k] + 3.0 * u * u * t * b[k] + 3.0 * u * t * t * c[k] + t * t * t * e[k])
            };
            points.push(a);
            points.extend((1..=steps).map(|i| at(i as f32 / steps as f32)));
        }
        sets.push((i, dashes(&points), r.selected));
    }
    *made = hashes;
    drop(made);
    let selected: BTreeSet<u64> = rails.iter().enumerate().filter(|(_, r)| r.selected).map(|(i, _)| i as u64).collect();
    // (Rails once were retained meshes: the mesh line program has no width.)
    physics_draw::retain_line_sets(RAIL_OWNER, Vec::new(), &std::collections::HashSet::new());
    // In draw_rails' order (RAILS, SELECTED_RAILS, DASHED): the game's thread draws them while the UI's sets them.
    let mut shown = RAILS.lock().unwrap();
    *SELECTED_RAILS.lock().unwrap() = selected;
    let mut dashed = DASHED.lock().unwrap();
    dashed.truncate(rails.len());
    dashed.resize_with(rails.len(), Vec::new);
    for (i, d, _) in sets {
        dashed[i] = d;
    }
    let _old = std::mem::replace(&mut *shown, rails);
}

/// How big a rail's point is drawn, in pixels of the window, and its dark edge.
pub const POINT_SIZE: f32 = 6.0;
const POINT_EDGE: f32 = 1.0;
const POINT_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 0.9];
const POINT_EDGE_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.9];

/// Dash and gap lengths along a rail, in metres.
const DASH: f32 = 1.2;
const GAP: f32 = 0.8;

/// The dashes along a polyline: pieces of it DASH long, GAP apart.
fn dashes(points: &[Vec3]) -> Vec<(Vec3, Vec3)> {
    let mut out = Vec::new();
    let (mut on, mut left) = (true, DASH);
    let mut start = points.first().copied().unwrap_or([0.0; 3]);
    for w in points.windows(2) {
        let (mut from, to) = (w[0], w[1]);
        let mut length = dist2(from, to).sqrt();
        while length > 0.0 {
            let take = left.min(length);
            let t = take / length;
            let at: Vec3 = std::array::from_fn(|k| from[k] + (to[k] - from[k]) * t);
            if on {
                out.push((start, at));
            }
            start = at;
            from = at;
            length -= take;
            left -= take;
            if left <= 1e-4 {
                on = !on;
                left = if on { DASH } else { GAP };
            }
        }
    }
    out
}

fn dist2(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

/// Each rail's dashes (indexed as RAILS).
static DASHED: Mutex<Vec<Vec<(Vec3, Vec3)>>> = Mutex::new(Vec::new());

/// The owner of the rails among physics_draw's retained lines.
const RAIL_OWNER: u8 = 2;
static RAIL_HASHES: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static SELECTED_RAILS: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

static SHOW: AtomicBool = AtomicBool::new(false);
/// The spawned PreActors (with their hashes) whose types have a primitive model, refreshed off the render thread.
static SHOWN: Mutex<Vec<(u64, u64, Arc<Primitive>)>> = Mutex::new(Vec::new());

/// The selected actor's primitive (PreActor, hash, shape), where it has one.
static ONE: Mutex<Option<(u64, u64, Arc<Primitive>)>> = Mutex::new(None);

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
pub fn install(addrs: At) {
    AT.give(addrs);
    start_refresh();
    use crate::profile::libs::gsys::model_scene::{add_debug_drawer, Drawer};
    add_debug_drawer(Drawer { wants, draw, last: false });
    add_debug_drawer(Drawer { wants: wants_selected, draw: draw_selected, last: true });
}

/// Whether primitive models are drawn.
pub fn shown() -> bool {
    SHOW.load(Ordering::Relaxed)
}

/// Shows or hides the primitive models.
pub fn show(on: bool) {
    if on && !SHOW.swap(true, Ordering::Relaxed) {
        LISTED_AT.store(u64::MAX, Ordering::Relaxed);
        start_refresh();
    }
    SHOW.store(on, Ordering::Relaxed);
}

/// The types of the spawned actors with a primitive model (and how many), and those the editor hides.
static TYPES: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());
static HIDDEN: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());

/// The shown types with their counts and whether each is hidden.
pub fn types() -> Vec<(String, usize, bool)> {
    let hidden = HIDDEN.lock().unwrap();
    TYPES.lock().unwrap().iter().map(|(t, n)| (t.clone(), *n, hidden.contains(t))).collect()
}

/// Hides or shows the primitive models of actor type `name` (listed again at the next frame).
pub fn set_hidden(name: &str, hide: bool) {
    let mut hidden = HIDDEN.lock().unwrap();
    let changed = if hide { hidden.insert(name.to_string()) } else { hidden.remove(name) };
    if changed {
        LISTED_AT.store(u64::MAX, Ordering::Relaxed);
    }
}

/// The actor registry's change count the shown list was made at.
static LISTED_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

/// Has the game list the spawned actors with a primitive model while they are shown, as part of its frame, again when it has made or freed one.
fn start_refresh() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !STARTED.swap(true, Ordering::Relaxed) {
        crate::profile::game_thread::each_frame(refresh);
    }
}

/// The box around the lines drawn for `pre_actor`'s shape (min, max), where it has one drawn.
pub fn shape_bounds(pre_actor: u64) -> Option<([f32; 3], [f32; 3])> {
    let (p, h, primitive) = ONE.lock().unwrap().clone().filter(|e| e.0 == pre_actor)?;
    let (lines, _) = shape_geometry(&primitive, PreActor(p).placement(h)?, shape_type(&primitive, p));
    let points = lines.iter().flatten();
    let min = points.clone().fold([f32::MAX; 3], |a, p| [0, 1, 2].map(|k| a[k].min(p[k])));
    let max = points.fold([f32::MIN; 3], |a, p| [0, 1, 2].map(|k| a[k].max(p[k])));
    (min[0] <= max[0]).then_some((min, max))
}

/// Each shown primitive model's actor (its PreActor), where it is placed, and its boxes' edges in the world, each frame
/// while they are shown: the editor draws their origins and selects by them and by the edges.
pub struct Shown {
    pub pre_actor: u64,
    pub origin: [f32; 3],
    /// Every line drawn for it, in the world.
    pub edges: Vec<[[f32; 3]; 2]>,
    /// Its boxes' faces (corner quads), in the world.
    pub faces: Vec<[[f32; 3]; 4]>,
}

static ORIGINS: Mutex<Vec<Shown>> = Mutex::new(Vec::new());

/// The shown primitive models.
pub fn origins() -> std::sync::MutexGuard<'static, Vec<Shown>> {
    if !SHOW.load(Ordering::Relaxed) {
        ORIGINS.lock().unwrap().clear();
    }
    ORIGINS.lock().unwrap()
}

/// The lines drawn for a primitive (as draw_shape draws them) and its boxes' faces, in the world, placed at (position,
/// rotation by rows, scale) as drawn.
fn shape_geometry(primitive: &Primitive, (pos, rot, scale): ([f32; 3], [f32; 9], [f32; 3]), shape_type: Option<i32>) -> (Vec<[Vec3; 2]>, Vec<[Vec3; 4]>) {
    let (shapes, s) = primitive.placed(scale, shape_type);
    let world = |p: Vec3| -> Vec3 { std::array::from_fn(|r| (0..3).map(|c| rot[r * 3 + c] * p[c] * s[c]).sum::<f32>() + pos[r]) };
    let (mut lines, mut faces) = (Vec::new(), Vec::new());
    let arc = |lines: &mut Vec<[Vec3; 2]>, c: Vec3, u: Vec3, v: Vec3, r: f32, from: f32, to: f32| {
        let at = |t: f32| world(add(c, add(scale_v(u, r * t.cos()), scale_v(v, r * t.sin()))));
        for i in 0..CIRCLE {
            let (a, b) = (from + (to - from) * i as f32 / CIRCLE as f32, from + (to - from) * (i + 1) as f32 / CIRCLE as f32);
            lines.push([at(a), at(b)]);
        }
    };
    let tau = std::f32::consts::TAU;
    for shape in &shapes {
        match *shape {
            Shape::Box { min, max } => {
                let c = |i: usize| world([if i & 1 != 0 { max[0] } else { min[0] }, if i & 2 != 0 { max[1] } else { min[1] }, if i & 4 != 0 { max[2] } else { min[2] }]);
                for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
                    lines.push([c(a), c(b)]);
                }
                for q in [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]] {
                    faces.push(q.map(c));
                }
            }
            Shape::Sphere { center, radius } => {
                for (u, v) in [([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0])] {
                    arc(&mut lines, center, u, v, radius, 0.0, tau);
                }
            }
            Shape::Cylinder { a, b, radius } | Shape::Capsule { a, b, radius } => {
                let (u, v) = perpendicular(sub(b, a));
                for c in [a, b] {
                    arc(&mut lines, c, u, v, radius, 0.0, tau);
                }
                for k in 0..4 {
                    let t = k as f32 * std::f32::consts::FRAC_PI_2;
                    let off = add(scale_v(u, radius * t.cos()), scale_v(v, radius * t.sin()));
                    lines.push([world(add(a, off)), world(add(b, off))]);
                }
            }
            Shape::Cone { base, apex, radius } => {
                let (u, v) = perpendicular(sub(apex, base));
                arc(&mut lines, base, u, v, radius, 0.0, tau);
                for k in 0..4 {
                    let t = k as f32 * std::f32::consts::FRAC_PI_2;
                    lines.push([world(add(base, add(scale_v(u, radius * t.cos()), scale_v(v, radius * t.sin())))), world(apex)]);
                }
            }
            Shape::Hemisphere { center, up, radius } => {
                let (u, v) = perpendicular(up);
                let up = normalize(up);
                arc(&mut lines, center, u, v, radius, 0.0, tau);
                for side in [u, v] {
                    arc(&mut lines, center, side, up, radius, 0.0, std::f32::consts::PI);
                }
            }
        }
    }
    (lines, faces)
}

/// The shape type the blackboard of the actor `pre_actor` stands for gives, where its type's shape is picked by it.
fn shape_type(primitive: &Primitive, pre_actor: u64) -> Option<i32> {
    use crate::profile::engines::modulesystem::engine::component::blackboard::Blackboard;
    primitive.typed?;
    // SAFETY: a live actor's; the shapes are made on the game's thread.
    unsafe { Blackboard::of(PreActor(pre_actor).actor()?)?.s32(banc_primitive::SHAPE_TYPE_KEY) }
}

fn scale_v(a: Vec3, s: f32) -> Vec3 {
    scale(a, s)
}

fn refresh() {
    use crate::profile::engines::modulesystem::engine::actor::actor_mgr::{self, ActorMgr};
    // The selected actor's own shape, drawn whether or not primitives are shown (an entry the editor added is not among
    // the spawned ones listed below).
    let one = SELECTED.lock().unwrap().filter(|_| crate::host::workspace::is_active()).and_then(|(p, h)| {
        let primitive = banc_primitive::lookup(&PreActor(p).type_name()?)?;
        Some((p, h, primitive))
    });
    *ONE.lock().unwrap() = one;
    if !SHOW.load(Ordering::Relaxed) {
        return;
    }
    {
        let now: Vec<Shown> = SHOWN
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(p, h, primitive)| {
                let placed = PreActor(*p).placement(*h)?;
                let (edges, faces) = shape_geometry(primitive, placed, shape_type(primitive, *p));
                Some(Shown { pre_actor: *p, origin: placed.0, edges, faces })
            })
            .collect();
        *ORIGINS.lock().unwrap() = now;
    }
    // Rebuilt when the registry changes or the editor adds / loses an entry.
    let now = actor_mgr::changes().wrapping_add((super::live_edits::all().len() as u64) << 48);
    if LISTED_AT.swap(now, Ordering::Relaxed) == now {
        return;
    }
    let Some(mgr) = ActorMgr::instance() else { return };
    let hidden = HIDDEN.lock().unwrap().clone();
    let mut types: std::collections::BTreeMap<String, usize> = Default::default();
    // SAFETY: as part of the game's frame, on its thread.
    let mut list: Vec<(u64, u64, Arc<Primitive>)> = unsafe { mgr.placed() }
        .into_iter()
        .filter_map(|s| {
            let primitive = banc_primitive::lookup(&s.type_name)?;
            *types.entry(s.type_name.clone()).or_default() += 1;
            (!hidden.contains(&s.type_name)).then_some((s.pre_actor, s.hash, primitive))
        })
        .collect();
    // Entries the editor added: their PreActors are not in a loaded map file's group, so the registry's list misses them.
    for p in super::live_edits::all() {
        if list.iter().any(|l| l.0 == p.0) {
            continue;
        }
        let (Some(hash), Some(type_name)) = (p.hash(), p.type_name()) else { continue };
        let Some(primitive) = banc_primitive::lookup(&type_name) else { continue };
        *types.entry(type_name.clone()).or_default() += 1;
        if !hidden.contains(&type_name) {
            list.push((p.0, hash, primitive));
        }
    }
    *TYPES.lock().unwrap() = types.into_iter().collect();
    // Swapped, so the old list is freed after the lock: drawing waits on it.
    let _old = std::mem::replace(&mut *SHOWN.lock().unwrap(), list);
}

/// Whether there is something to draw in the layer named `layer`: in the world's, while primitive models are shown or an
/// actor is selected in the editor.
fn wants(layer: &str) -> bool {
    let editing = crate::host::workspace::is_active() && (SELECTED.lock().unwrap().is_some() || !RAILS.lock().unwrap().is_empty() || crate::profile::engines::modulesystem::engine::model::model_view::drawing());
    AT.get().is_some_and(|a| layer == a.world_layer) && (SHOW.load(Ordering::Relaxed) || editing)
}

/// Whether `layer` is the world's layer, the one the editor's drawers draw in.
pub fn is_world_layer(layer: &str) -> bool {
    AT.get().is_some_and(|a| layer == a.world_layer)
}

/// A debug draw's camera view (row-major 3x4), projection (4x4) and camera position.
pub unsafe fn view(d: &crate::profile::libs::gsys::model_scene::DebugDraw) -> Option<(*const [f32; 12], *const [f32; 16], [f32; 3])> {
    let a = AT.get()?;
    Some((
        (d.camera + a.camera_matrix) as *const [f32; 12],
        (d.projection + a.projection_matrix) as *const [f32; 16],
        *((d.camera + a.camera_position) as *const Vec3),
    ))
}

unsafe fn draw(d: &crate::profile::libs::gsys::model_scene::DebugDraw) {
    let list = SHOWN.lock().unwrap();
    let selected = SELECTED.lock().unwrap().filter(|_| crate::host::workspace::is_active()).map(|s| s.0);
    let one = ONE.lock().unwrap().clone().filter(|e| Some(e.0) == selected);
    let shown = SHOW.load(Ordering::Relaxed);
    if shown && !list.is_empty() {
        draw_primitives(d.ctx, d.camera, d.projection, &list, selected);
    }
    if let Some(one) = one.filter(|e| !shown || !list.iter().any(|l| l.0 == e.0)) {
        draw_primitives(d.ctx, d.camera, d.projection, &[one], selected);
    }
    drop(list);
    if crate::host::workspace::is_active() {
        draw_rails(d.ctx, d.camera, d.projection, false);
    }
}

fn wants_selected(layer: &str) -> bool {
    wants(layer) && crate::host::workspace::is_active()
}

/// What is over everything, the other drawers' lines too: the selected rail and point, the bones, and the axes of the
/// one selected.
unsafe fn draw_selected(d: &crate::profile::libs::gsys::model_scene::DebugDraw) {
    draw_rails(d.ctx, d.camera, d.projection, true);
    draw_bones(d.ctx, d.camera, d.projection);
    let selected = *SELECTED.lock().unwrap();
    if let Some((pre_actor, hash)) = selected {
        // A selected primitive model is shown in the selection's colour (no box of its own then).
        let shown = ONE.lock().unwrap().as_ref().is_some_and(|e| e.0 == pre_actor);
        draw_axes(d.ctx, d.camera, d.projection, pre_actor, hash, !shown);
    }
}

unsafe fn draw_axes(ctx: u64, camera: u64, projection: u64, pre_actor: u64, hash: u64, with_box: bool) {
    let placed = PreActor(pre_actor).placement(hash);
    let bounds = crate::profile::engines::modulesystem::editor::picking::selected_bounds(hash);
    if placed.is_none() && bounds.is_none() {
        return;
    }
    let view = (camera + l().camera_matrix) as *const [f32; 12];
    let proj = (projection + l().projection_matrix) as *const [f32; 16];
    if !DevTools::apply_line_state(ctx, true) || !DevTools::begin_draw_imm(ctx, view, proj) {
        return;
    }
    // A box where the one selected has no outline (metal/outline.rs): a handle, or a GPU backend without outlines.
    if let Some(b) = bounds.filter(|_| with_box && !crate::profile::engines::modulesystem::editor::picking::outlined()) {
        DevTools::draw_bound_box_imm(ctx, &b.min, &b.max, &SELECTED_COLOR, width());
    }
    let Some((pos, rot, _)) = placed else { return };
    let mut world = [0.0f32; 12];
    for r in 0..3 {
        world[r * 4..r * 4 + 3].copy_from_slice(&rot[r * 3..r * 3 + 3]);
        world[r * 4 + 3] = pos[r];
    }
    DevTools::draw_axis_imm(ctx, &world, AXIS_LENGTH, width(), 1.0);
}

/// The bones of the actor whose model the editor shows, over everything, the selected one in the selection's colour.
unsafe fn draw_bones(ctx: u64, camera: u64, projection: u64) {
    use crate::profile::engines::modulesystem::engine::model::model_view;
    if !model_view::drawing() {
        return;
    }
    let lines = model_view::lines(model_view::selected());
    if lines.is_empty() {
        return;
    }
    let view = (camera + l().camera_matrix) as *const [f32; 12];
    let proj = (projection + l().projection_matrix) as *const [f32; 16];
    if !DevTools::apply_line_state(ctx, true) || !DevTools::begin_draw_imm(ctx, view, proj) {
        return;
    }
    let width = width();
    for (a, b, selected) in lines {
        let color = if selected { SELECTED_COLOR } else { COLOR };
        DevTools::draw_line_imm(ctx, &a, &b, &color, width);
    }
}

/// The rails shown: hidden by the scene, or (`on_top`) the one selected, over everything.
unsafe fn draw_rails(ctx: u64, camera: u64, projection: u64, on_top: bool) {
    let rails = RAILS.lock().unwrap();
    if rails.is_empty() {
        return;
    }
    let view = (camera + l().camera_matrix) as *const [f32; 12];
    let proj = (projection + l().projection_matrix) as *const [f32; 16];
    let selected = SELECTED_RAILS.lock().unwrap().clone();
    let dashed = DASHED.lock().unwrap();
    let planes = physics_draw::frustum(&*view, &*proj);
    if !DevTools::apply_line_state(ctx, on_top) || !DevTools::begin_draw_imm(ctx, view, proj) {
        return;
    }
    let width = width();
    for (i, d) in dashed.iter().enumerate().filter(|(i, _)| selected.contains(&(*i as u64)) == on_top) {
        let color = if rails.get(i).is_some_and(|r| r.selected) { SELECTED_COLOR } else { COLOR };
        for (a, b) in d {
            let mid = std::array::from_fn(|k| (a[k] + b[k]) * 0.5);
            if physics_draw::in_view(&planes, mid, DASH) {
                DevTools::draw_line_imm(ctx, a, b, &color, width);
            }
        }
    }
    // The points: squares facing the view, each a line as long as it is wide.
    if !on_top {
        let (m, p) = (&*view, &*proj);
        let Some((_, _, _, height)) = super::main_view::viewport() else { return };
        let pixel = width / crate::gpu::outline_width();
        for at in rails.iter().flat_map(|r| &r.points) {
            let ahead = -(m[8] * at[0] + m[9] * at[1] + m[10] * at[2] + m[11]);
            if ahead <= 0.0 || !physics_draw::in_view(&planes, *at, 0.0) {
                continue;
            }
            for (size, color) in [(POINT_SIZE + 2.0 * POINT_EDGE, &POINT_EDGE_COLOR), (POINT_SIZE, &POINT_COLOR)] {
                let size = size * pixel;
                // Half of it in the world: the picture is 2 / proj[1][1] high a metre ahead.
                let half = size * ahead / (p[5].abs() * height as f32);
                let end = |s: f32| -> Vec3 { std::array::from_fn(|k| at[k] + s * half * m[k]) };
                DevTools::draw_line_imm(ctx, &end(-1.0), &end(1.0), color, size);
            }
        }
    }
    // The selected point's handle, through the point, over everything.
    if on_top {
        for [at, back, out] in rails.iter().filter_map(|r| r.handle) {
            DevTools::draw_line_imm(ctx, &back, &out, &HANDLE_COLOR, width);
            DevTools::draw_axis_imm(ctx, &[1.0, 0.0, 0.0, out[0], 0.0, 1.0, 0.0, out[1], 0.0, 0.0, 1.0, out[2]], HANDLE_TIP, width, 1.0);
            let _ = at;
        }
    }
}

unsafe fn draw_primitives(ctx: u64, camera: u64, projection: u64, list: &[(u64, u64, Arc<Primitive>)], selected: Option<u64>) {
    let view_mtx = *((camera + l().camera_matrix) as *const [f32; 12]);
    let eye = *((camera + l().camera_position) as *const Vec3);
    let proj = (projection + l().projection_matrix) as *const [f32; 16];
    if !DevTools::apply_line_state(ctx, false) {
        return;
    }
    for (pre_actor, hash, primitive) in list.iter() {
        let Some((pos, rot, scale)) = PreActor(*pre_actor).placement(*hash) else { continue };
        let d = [pos[0] - eye[0], pos[1] - eye[1], pos[2] - eye[2]];
        if !(d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= DRAW_DISTANCE * DRAW_DISTANCE) {
            continue;
        }
        // The actor's local space seen from the camera: view * (translate * rotate * scale), or without the scale where
        // the shapes are sized from it.
        let (shapes, applied) = primitive.placed(scale, shape_type(primitive, *pre_actor));
        let mut world = [0.0f32; 12];
        for r in 0..3 {
            for c in 0..3 {
                world[r * 4 + c] = rot[r * 3 + c] * applied[c];
            }
            world[r * 4 + 3] = pos[r];
        }
        let model_view = mul34(&view_mtx, &world);
        if !DevTools::begin_draw_imm(ctx, &model_view, proj) {
            return;
        }
        // No shape known (a type without a model and without a stand-in shape): its axes, as the selected one's.
        if shapes.is_empty() {
            const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
            DevTools::draw_axis_imm(ctx, &IDENTITY, AXIS_LENGTH, width(), 1.0);
        }
        let pen = (if selected == Some(*pre_actor) { SELECTED_COLOR } else { COLOR }, width());
        for shape in &shapes {
            draw_shape(ctx, shape, pen);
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

unsafe fn draw_shape(ctx: u64, shape: &Shape, (color, width): (dev::Color, f32)) {
    match *shape {
        Shape::Box { min, max } => DevTools::draw_bound_box_imm(ctx, &min, &max, &color, width),
        Shape::Sphere { center, radius } => {
            for (u, v) in [([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0])] {
                circle(ctx, center, u, v, radius, 0.0, std::f32::consts::TAU, (color, width));
            }
        }
        Shape::Cylinder { a, b, radius } | Shape::Capsule { a, b, radius } => {
            let (u, v) = perpendicular(sub(b, a));
            for c in [a, b] {
                circle(ctx, c, u, v, radius, 0.0, std::f32::consts::TAU, (color, width));
            }
            for k in 0..4 {
                let t = k as f32 * std::f32::consts::FRAC_PI_2;
                let off = add(scale(u, radius * t.cos()), scale(v, radius * t.sin()));
                DevTools::draw_line_imm(ctx, &add(a, off), &add(b, off), &color, width);
            }
            if let Shape::Capsule { .. } = *shape {
                // The half-spheres: two arcs over each end.
                let axis = normalize(sub(b, a));
                for (c, dir) in [(b, axis), (a, scale(axis, -1.0))] {
                    for side in [u, v] {
                        circle(ctx, c, side, dir, radius, 0.0, std::f32::consts::PI, (color, width));
                    }
                }
            }
        }
        Shape::Cone { base, apex, radius } => {
            let (u, v) = perpendicular(sub(apex, base));
            circle(ctx, base, u, v, radius, 0.0, std::f32::consts::TAU, (color, width));
            for k in 0..4 {
                let t = k as f32 * std::f32::consts::FRAC_PI_2;
                let rim = add(base, add(scale(u, radius * t.cos()), scale(v, radius * t.sin())));
                DevTools::draw_line_imm(ctx, &rim, &apex, &color, width);
            }
        }
        Shape::Hemisphere { center, up, radius } => {
            let (u, v) = perpendicular(up);
            let up = normalize(up);
            circle(ctx, center, u, v, radius, 0.0, std::f32::consts::TAU, (color, width));
            for side in [u, v] {
                circle(ctx, center, side, up, radius, 0.0, std::f32::consts::PI, (color, width));
            }
        }
    }
}

/// An arc of radius `r` around `c` in the plane of unit vectors `u`, `v`, from angle `from` to `to`.
unsafe fn circle(ctx: u64, c: Vec3, u: Vec3, v: Vec3, r: f32, from: f32, to: f32, (color, width): (dev::Color, f32)) {
    let at = |t: f32| add(c, add(scale(u, r * t.cos()), scale(v, r * t.sin())));
    let mut prev = at(from);
    for i in 1..=CIRCLE {
        let next = at(from + (to - from) * i as f32 / CIRCLE as f32);
        DevTools::draw_line_imm(ctx, &prev, &next, &color, width);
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

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The world's layer (others: the inventory's 3D models, ...).
    pub world_layer: &'static str,
    /// sead::LookAtCamera: its view matrix (row-major 3x4) and position.
    pub camera_matrix: u64,
    pub camera_position: u64,
    /// sead::Projection: its matrix (4x4), kept up to date by the game before the layer draws.
    pub projection_matrix: u64,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();

fn l() -> &'static At {
    AT.get().expect("debug_draw: not given")
}

/// The actor types shown as primitive models (things without a model of their own), each with how many are spawned and
/// whether it is drawn; a search narrows the list.
#[derive(Default)]
pub struct Visibility {
    search: String,
}

pub enum Property {
    Search,
    All(bool),
    Type(String),
}

impl Visibility {
    fn listed(&self) -> impl Iterator<Item = (String, usize, bool)> {
        let search = self.search.to_lowercase();
        types().into_iter().filter(move |t| search.is_empty() || t.0.to_lowercase().contains(&search))
    }
}

impl Reflexible for Visibility {
    type Property = Property;

    fn gen_message(&self, ctx: &mut Context<Property>) {
        if super::with(|b| b.primitives_shown()).flatten() != Some(true) {
            ctx.note("BancPrimitiveModel is hidden (View).");
            return;
        }
        ctx.text_box(Property::Search, "Search", &self.search);
        ctx.buttons([(Property::All(true), "Show all"), (Property::All(false), "Hide all")]);
        ctx.separator();
        ctx.scrolled(|ctx| {
            for (name, count, hidden) in self.listed() {
                let label = format!("{name}  ({count})");
                ctx.check_box(Property::Type(name), &label, "", !hidden);
            }
        });
    }

    fn listen_property_event(&mut self, event: PropertyEvent<Property>) {
        match event {
            PropertyEvent::Text(Property::Search, to) => self.search = to,
            PropertyEvent::Chosen(Property::All(on)) => self.listed().for_each(|t| set_hidden(&t.0, !on)),
            PropertyEvent::Checked(Property::Type(name), on) => set_hidden(&name, !on),
            _ => {}
        }
    }
}
