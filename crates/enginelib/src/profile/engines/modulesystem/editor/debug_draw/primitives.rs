// The actors the map editor showed as primitive models (banc_primitive) as wire shapes: which are shown, their edges and
// faces for the editor's clicks, and their drawing.

use super::*;
use crate::profile::libs::sead::math::transform::mul34;
use crate::profile::libs::sead::math::vector::{add, cross, normalize, scale, sub};

/// How far from the camera primitive models (and collision) are drawn.
pub const DRAW_DISTANCE: f32 = 200.0;
/// How near an edge a click selects its box (boxes are selected by their edges), in pixels of the picture.
pub const LINE_WIDTH: f32 = 5.0;
/// Segments of a drawn circle.
const CIRCLE: usize = 24;


static SHOW: AtomicBool = AtomicBool::new(false);
/// The spawned PreActors (with their hashes) whose types have a primitive model, refreshed off the render thread.
static SHOWN: Mutex<Vec<(u64, u64, Arc<Primitive>)>> = Mutex::new(Vec::new());

/// Whether primitive models are drawn; None where the game's debug drawing is not set up.
pub fn shown() -> Option<bool> {
    crate::profile::libs::gsys::model_scene::LAYER_AT.get()?;
    Some(SHOW.load(Ordering::Relaxed))
}

/// Shows or hides the primitive models.
pub fn show(on: bool) {
    if on && !SHOW.swap(true, Ordering::Relaxed) {
        LISTED_AT.store(u64::MAX, Ordering::Relaxed);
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

/// The box around the lines drawn for a primitive (min, max).
pub(super) fn bounds(p: u64, h: u64, primitive: &Primitive) -> Option<(Vec3, Vec3)> {
    let (lines, _) = shape_geometry(primitive, PreActor(p).placement(h)?, shape_type(primitive, p));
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

/// The lines a shape is drawn with, in its own space.
fn lines_of(shape: &Shape) -> Vec<[Vec3; 2]> {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let mut lines = Vec::new();
    // An arc around `c` in the plane of unit vectors `u`, `v`, from angle 0 to `to`.
    let arc = |lines: &mut Vec<[Vec3; 2]>, c: Vec3, u: Vec3, v: Vec3, r: f32, to: f32| {
        let at = |i: usize| on_circle(c, u, v, r, to * i as f32 / CIRCLE as f32);
        lines.extend((0..CIRCLE).map(|i| [at(i), at(i + 1)]));
    };
    match *shape {
        Shape::Box { min, max } => {
            let c = |i: usize| corner(min, max, i);
            lines.extend([(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)].map(|(a, b)| [c(a), c(b)]));
        }
        Shape::Sphere { center, radius } => {
            for (u, v) in [([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0])] {
                arc(&mut lines, center, u, v, radius, TAU);
            }
        }
        Shape::Cylinder { a, b, radius } | Shape::Capsule { a, b, radius } => {
            let (u, v) = perpendicular(sub(b, a));
            for c in [a, b] {
                arc(&mut lines, c, u, v, radius, TAU);
            }
            lines.extend((0..4).map(|k| k as f32 * FRAC_PI_2).map(|t| [on_circle(a, u, v, radius, t), on_circle(b, u, v, radius, t)]));
            if let Shape::Capsule { .. } = *shape {
                // The half-spheres: two arcs over each end.
                let axis = normalize(sub(b, a));
                for (c, dir) in [(b, axis), (a, scale(axis, -1.0))] {
                    for side in [u, v] {
                        arc(&mut lines, c, side, dir, radius, PI);
                    }
                }
            }
        }
        Shape::Cone { base, apex, radius } => {
            let (u, v) = perpendicular(sub(apex, base));
            arc(&mut lines, base, u, v, radius, TAU);
            lines.extend((0..4).map(|k| [on_circle(base, u, v, radius, k as f32 * FRAC_PI_2), apex]));
        }
        Shape::Hemisphere { center, up, radius } => {
            let (u, v) = perpendicular(up);
            arc(&mut lines, center, u, v, radius, TAU);
            for side in [u, v] {
                arc(&mut lines, center, side, normalize(up), radius, PI);
            }
        }
    }
    lines
}

fn on_circle(c: Vec3, u: Vec3, v: Vec3, r: f32, t: f32) -> Vec3 {
    add(c, add(scale(u, r * t.cos()), scale(v, r * t.sin())))
}

/// Corner `i` of a box: a bit an axis, the maximum where it is set.
fn corner(min: Vec3, max: Vec3, i: usize) -> Vec3 {
    std::array::from_fn(|k| if i >> k & 1 != 0 { max[k] } else { min[k] })
}

/// The lines drawn for a primitive and its boxes' faces, in the world, placed at (position, rotation by rows, scale) as drawn.
fn shape_geometry(primitive: &Primitive, (pos, rot, scale): ([f32; 3], [f32; 9], [f32; 3]), shape_type: Option<i32>) -> (Vec<[Vec3; 2]>, Vec<[Vec3; 4]>) {
    let (shapes, s) = primitive.placed(scale, shape_type);
    let world = |p: Vec3| -> Vec3 { std::array::from_fn(|r| (0..3).map(|c| rot[r * 3 + c] * p[c] * s[c]).sum::<f32>() + pos[r]) };
    let lines = shapes.iter().flat_map(lines_of).map(|l| l.map(world)).collect();
    let mut faces = Vec::new();
    for shape in &shapes {
        if let Shape::Box { min, max } = *shape {
            faces.extend([[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]].map(|q| q.map(|i| world(corner(min, max, i)))));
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

/// Lists what is shown again, when the actors or what is hidden changed.
pub(super) fn refresh() {
    use crate::profile::engines::modulesystem::engine::actor::actor_mgr::{self, ActorMgr};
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
    let now = actor_mgr::changes().wrapping_add((crate::profile::engines::modulesystem::engine::banc::live_edits::all().len() as u64) << 48);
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
    for p in crate::profile::engines::modulesystem::engine::banc::live_edits::all() {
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

/// Draws those shown, and the selected one's (`one`) if it is not among them.
pub(super) unsafe fn draw_shown(d: &DebugDraw, one: Option<(u64, u64, Arc<Primitive>)>, selected: Option<u64>) {
    let list = SHOWN.lock().unwrap();
    if shown() == Some(true) && !list.is_empty() {
        draw_primitives(d, &list, selected);
    }
    if let Some(one) = one.filter(|e| shown() != Some(true) || !list.iter().any(|l| l.0 == e.0)) {
        draw_primitives(d, &[one], selected);
    }
}

unsafe fn draw_primitives(d: &DebugDraw, list: &[(u64, u64, Arc<Primitive>)], selected: Option<u64>) {
    let Some((view, proj, eye)) = d.view() else { return };
    let ctx = d.ctx;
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
        let model_view = mul34(&*view, &world);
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

unsafe fn draw_shape(ctx: u64, shape: &Shape, (color, width): (dev::Color, f32)) {
    if let Shape::Box { min, max } = shape {
        return DevTools::draw_bound_box_imm(ctx, min, max, &color, width);
    }
    for [a, b] in lines_of(shape) {
        DevTools::draw_line_imm(ctx, &a, &b, &color, width);
    }
}

/// Two unit vectors perpendicular to `axis` and to each other.
fn perpendicular(axis: Vec3) -> (Vec3, Vec3) {
    let n = normalize(axis);
    let other = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let u = normalize(cross(n, other));
    (u, cross(n, u))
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
        if super::shown() != Some(true) {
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
