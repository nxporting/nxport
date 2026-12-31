// The collision viewer: the bodies of Phive's worlds as wireframes, run by the world layer's gsys::ModelScene::drawDebug
// next to debug_draw's drawer, in the colour Phive's config gives each collision layer; a compound by its instances,
// each where it is. Each shape's surface, as Havok builds it, is made once into a mesh of lines (a vertex buffer and an
// index stream in one block of agl GPU memory). Placements that stayed where they were (scenery: compound instances and
// single bodies, many small placements) are baked, whole, into one mesh per cell of the world, made again only when
// what is in the cell changes; what moves is drawn by its shape's mesh with its own matrix. Nothing depends on where
// the camera is: each frame the draw keeps the meshes whose bounding sphere is in the view frustum.
// The blocks come from sead heaps over memory the engine adds (as a development unit's extra memory): each refresh
// that meets new shapes makes one heap of what their blocks need, freed with the last of its shapes. A version without
// a mesh program's data (draw_capsule's or dev_util's) draws the edges as agl's immediate lines instead. A click can
// pick collision: the nearest triangle the ray meets and the map entry that owns it. What is shown is chosen by world
// (entities, which collide, and sensors, which only overlap), by kind (Kind: what a body is for, each with its own line
// style and, where the config gives a layer no colour, its own colour) and by layer.

mod kind;
mod line_sets;
mod meshes;
mod message;
mod pick;

pub use self::kind::Kind;
pub use self::line_sets::{draw_line_sets, retain_line_sets, LineSet};
pub use self::message::PhysicsDraw;
pub use self::pick::{last_hit, pick, picking, set_picking, take_hit, Hit};
use self::kind::*;
use self::meshes::*;
use self::pick::*;

use std::collections::BTreeSet;

use rustc_hash::{FxHashMap as HashMap, FxHashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::profile::libs::gsys::model_scene::is_world_layer;
use crate::profile::libs::sead::math::transform::{affine, apply34, frustum, in_view, instance_matrix, mul34};
use crate::profile::libs::agl::utility::dev_tools::DevTools;
use crate::profile::libs::agl::common::gpu_mem_block::GpuMemBlock;
use crate::profile::libs::agl::common::index_stream::{self, IndexStream};
use crate::profile::libs::agl::common::vertex_buffer::VertexBuffer;
use crate::profile::libs::hknp::compound_shape::HknpCompoundShape;
use crate::profile::libs::hknp::shape::{HknpShape, SurfaceGeometry};
use crate::profile::libs::hknp::world::{HknpBody, MotionType};
use crate::profile::libs::phive::config::{Layer, Layers, PhiveConfig};
use crate::profile::libs::phive::rigid_body::FilterInfo;
use crate::profile::libs::phive::static_compound::StaticCompound;
use crate::profile::libs::phive::system::{CollisionFilter, System, WORLDS};
use crate::profile::libs::sead::heap::exp_heap::ExpHeap;

use crate::profile::libs::sead::math::vector::Vec3;

/// Immediate lines one pixel wide.
const LINE_WIDTH: f32 = 1.0;

static SHOW: AtomicBool = AtomicBool::new(false);
/// Which kinds are hidden (a bit each), and how many bodies there are of each.
static KINDS_HIDDEN: AtomicUsize = AtomicUsize::new(0);
static KIND_COUNTS: [AtomicUsize; Kind::ALL.len()] = [const { AtomicUsize::new(0) }; Kind::ALL.len()];
/// The colours the bodies of each kind are drawn in, those of the most bodies first.
static KIND_COLORS: Mutex<[Vec<[f32; 4]>; Kind::ALL.len()]> = Mutex::new([const { Vec::new() }; Kind::ALL.len()]);
/// Which worlds are shown: the entities, not the sensors.
static WORLD_SHOWN: [AtomicBool; WORLDS] = [AtomicBool::new(true), AtomicBool::new(false)];
/// Hidden layers (world, layer).
static HIDDEN: Mutex<BTreeSet<(usize, u32)>> = Mutex::new(BTreeSet::new());
/// Whose hits alone are shown.
static HITS_OF: Mutex<Option<HitsOf>> = Mutex::new(None);
/// What to draw, made each frame: a mesh, its matrix (row-major 3x4), its colour, and the sphere (center, radius in
/// the world) around it.
static BODIES: Mutex<Vec<Drawn>> = Mutex::new(Vec::new());

/// A mesh, its matrix, colour, bounding sphere, and for what moves the body whose transform (then the matrix from the
/// body to the shape) it is drawn with: read again at each draw, as the game's step lands between refresh and draw.
type Drawn = (MeshKey, [f32; 12], [f32; 4], Vec3, f32, Option<(HknpBody, [f32; 12])>);
/// What to draw without a mesh program's data: lines in the world and their colour.
static LINES: Mutex<Vec<(Vec3, Vec3, [f32; 4])>> = Mutex::new(Vec::new());
/// Each world's layers (names, colours) and how many of its bodies are in each.
static LAYERS: Mutex<[Vec<(Layer, usize)>; WORLDS]> = Mutex::new([Vec::new(), Vec::new()]);

// The game's objects live in memory of ours: the main thread makes and frees them, the render thread
// draws them.

/// Shapes that changed in place since their meshes were made.
static CHANGED: Mutex<Vec<HknpShape>> = Mutex::new(Vec::new());

/// `shape` changed in place: what is drawn of it is made again. From any thread, after the change.
pub fn shape_changed(shape: HknpShape) {
    if SHOW.load(Ordering::Relaxed) {
        CHANGED.lock().unwrap().push(shape);
    }
}

/// A shape of a body as drawn: its surface and where it is in the world (a 3x4 matrix by rows, scale included), whose
/// it is, and, in a compound, the instance it is.
struct Placed {
    shape: HknpShape,
    surface: Arc<Surface>,
    to_world: [f32; 12],
    /// From the body to the shape (its compound instances' matrices).
    local: [f32; 12],
    body: HknpBody,
    kind: Kind,
    layer: u32,
    instance: Option<(HknpCompoundShape, u16)>,
}

/// Adds the drawer to the model scenes' debug drawing.
pub fn install(addrs: At) {
    AT.give(addrs);
    crate::profile::libs::gsys::model_scene::add_debug_drawer(crate::profile::libs::gsys::model_scene::Drawer { wants, draw, last: false });
}

/// Whether collision is drawn.
pub fn shown() -> bool {
    SHOW.load(Ordering::Relaxed)
}

pub fn show(on: bool) {
    if on && !SHOW.swap(true, Ordering::Relaxed) {
        static STARTED: AtomicBool = AtomicBool::new(false);
        if !STARTED.swap(true, Ordering::Relaxed) {
            crate::profile::game_thread::each_frame(refresh);
        }
    }
    SHOW.store(on, Ordering::Relaxed);
}

pub fn world_shown(world: usize) -> bool {
    WORLD_SHOWN.get(world).is_some_and(|w| w.load(Ordering::Relaxed))
}

pub fn show_world(world: usize, on: bool) {
    if let Some(w) = WORLD_SHOWN.get(world) {
        w.store(on, Ordering::Relaxed);
    }
}

pub fn kind_shown(kind: Kind) -> bool {
    KINDS_HIDDEN.load(Ordering::Relaxed) & kind.bit() == 0
}

pub fn show_kind(kind: Kind, on: bool) {
    if on {
        KINDS_HIDDEN.fetch_and(!kind.bit(), Ordering::Relaxed);
    } else {
        KINDS_HIDDEN.fetch_or(kind.bit(), Ordering::Relaxed);
    }
}

/// What the collision shown is narrowed to the hits of.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum HitsOf {
    /// A layer (its world, its index).
    Layer(usize, u32),
    /// The body last clicked on.
    Picked,
}

/// The test for it, against the bodies of its world.
struct Hits {
    world: usize,
    layer: u32,
    filter: CollisionFilter,
    /// The body's own filter info where it is a body.
    body: Option<FilterInfo>,
}

impl HitsOf {
    fn test(self) -> Option<Hits> {
        let world_of = |world| System::instance()?.dynamics_framework()?.world(world);
        let (world, layer, body) = match self {
            HitsOf::Layer(world, layer) => (world, layer, None),
            HitsOf::Picked => {
                let hit = last_hit()?;
                // It may be gone since: only a body its world still has is read.
                let body = world_of(hit.world)?.hknp_world()?.bodies().into_iter().find(|b| *b == hit.body)?;
                let info = body.rigid_body()?.filter_info(hit.world)?;
                (hit.world, info.layer(), Some(info))
            }
        };
        Some(Hits { world, layer, filter: world_of(world)?.collision_filter()?, body })
    }
}

impl Hits {
    fn takes(&self, world: usize, body: HknpBody) -> bool {
        world == self.world
            && body.rigid_body().and_then(|r| r.filter_info(world)).is_some_and(|other| match self.body {
                Some(info) => self.filter.hit(info, other),
                None => self.filter.layers_hit(self.layer, other.layer()) && other.takes_layer(self.layer),
            })
    }
}

pub fn hits_of() -> Option<HitsOf> {
    *HITS_OF.lock().unwrap()
}

pub fn set_hits_of(of: Option<HitsOf>) {
    *HITS_OF.lock().unwrap() = of;
}

/// Those of `bodies`, world 0's, that are in the character layers.
pub fn characters(bodies: &[HknpBody]) -> Vec<HknpBody> {
    let (Some(at), Some(system)) = (AT.get(), System::instance()) else { return Vec::new() };
    let roles = Roles::new(at, system.config());
    let of_character = |b: &&HknpBody| b.rigid_body().and_then(|r| r.layer(0)).and_then(|l| roles.entity.get(l as usize).copied().flatten()) == Some(Kind::Character);
    bodies.iter().filter(of_character).copied().collect()
}

/// How many bodies of `kind` its world has.
pub fn kind_count(kind: Kind) -> usize {
    KIND_COUNTS[kind as usize].load(Ordering::Relaxed)
}

/// The colours the bodies of `kind` are drawn in (their layers'), those of the most bodies first; its own while there are none.
pub fn kind_colors(kind: Kind) -> Vec<[f32; 4]> {
    let colors = KIND_COLORS.lock().unwrap()[kind as usize].clone();
    if colors.is_empty() { vec![kind.color()] } else { colors }
}

/// The compound shapes of the loaded map sections, looked up again when the sets are others.
fn scenery_shapes() -> Arc<FxHashSet<u64>> {
    static LAST: Mutex<Option<(Vec<(u64, u32)>, Arc<FxHashSet<u64>>)>> = Mutex::new(None);
    let sets = StaticCompound::all();
    let ids: Vec<(u64, u32)> = sets.iter().map(|(s, id)| (s.0, *id)).collect();
    let mut last = LAST.lock().unwrap();
    if let Some((_, shapes)) = last.as_ref().filter(|l| l.0 == ids) {
        return shapes.clone();
    }
    let shapes: Arc<FxHashSet<u64>> = Arc::new(sets.iter().filter_map(|(s, _)| s.file()).flat_map(|f| f.shapes()).map(|s| s.0).collect());
    *last = Some((ids, shapes.clone()));
    shapes
}

/// A world's layers: name, colour, bodies in it, and whether it is hidden.
pub fn layers(world: usize) -> Vec<(String, [f32; 4], usize, bool)> {
    let hidden = HIDDEN.lock().unwrap();
    LAYERS.lock().unwrap().get(world).map_or(Vec::new(), |l| {
        l.iter().enumerate().map(|(i, (layer, n))| (layer.name.clone(), layer.color, *n, hidden.contains(&(world, i as u32)))).collect()
    })
}

pub fn set_layer_hidden(world: usize, layer: u32, hide: bool) {
    let mut hidden = HIDDEN.lock().unwrap();
    if hide {
        hidden.insert((world, layer));
    } else {
        hidden.remove(&(world, layer));
    }
}

/// Between two frames, while shown: the bodies near the camera, from the shown worlds and layers, with a mesh made for
/// each shape not seen before; the meshes of shapes no body has any more are freed, and the heaps none of whose meshes
/// are left; a pick asked for is answered. Off: everything made is freed.
fn refresh() {
    if !SHOW.load(Ordering::Relaxed) {
        // The lists first, so nothing drawn from now on names a retired mesh.
        BODIES.lock().unwrap().clear();
        CHANGED.lock().unwrap().clear();
        LINES.lock().unwrap().clear();
        let mut guard = MESHES.lock().unwrap();
        if let Some(meshes) = guard.as_mut() {
            meshes.retire_all();
            meshes.free_retired();
            let (heaps, bytes) = meshes.memory();
            log_memory(heaps, bytes);
            if meshes.retired.is_empty() && meshes.extras.is_empty() {
                *guard = None;
            }
        }
        return;
    }
    let (Some(at), Some(system)) = (AT.get(), System::instance()) else { return };
    let config = system.config();
    let framework = system.dynamics_framework();
    let hidden = HIDDEN.lock().unwrap().clone();
    let hits = hits_of().and_then(HitsOf::test);
    let meshes_drawn = DevTools::mesh_vertex_layout().is_some();
    let roles = Roles::new(at, config);
    let scenery = scenery_shapes();
    let mut counts = [0usize; Kind::ALL.len()];
    let mut colors: [Vec<([f32; 4], usize)>; Kind::ALL.len()] = Default::default();
    let mut placed: Vec<Placed> = Vec::new();
    let mut seen = FxHashSet::default();
    let mut layers: [Vec<(Layer, usize)>; WORLDS] = [Vec::new(), Vec::new()];
    let mut guard = MESHES.lock().unwrap();
    let meshes = guard.get_or_insert_with(Meshes::default);
    let changed = std::mem::take(&mut *CHANGED.lock().unwrap());
    let (mut stale, mut dirty) = if changed.is_empty() { Default::default() } else { meshes.forget(&changed) };
    let level_of_detail = at.level_of_detail;
    for world in 0..WORLDS {
        layers[world] = layer_table(config, LAYER_TABLES[world]).into_iter().map(|l| (l, 0)).collect();
        let Some(hknp) = framework.and_then(|f| f.world(world)).and_then(|w| w.hknp_world()) else { continue };
        for body in hknp.bodies() {
            let Some(layer) = body.rigid_body().and_then(|r| r.layer(world)) else { continue };
            if let Some(l) = layers[world].get_mut(layer as usize) {
                l.1 += 1;
            }
            let kind = roles.kind(body, world, layer, &scenery);
            counts[kind as usize] += 1;
            let color = color_of(&layers, kind, layer);
            let of_kind = &mut colors[kind as usize];
            match of_kind.iter_mut().find(|c| c.0 == color) {
                Some(c) => c.1 += 1,
                None => of_kind.push((color, 1)),
            }
            let left_out = hits.as_ref().is_some_and(|h| !h.takes(world, body));
            if !world_shown(world) || !kind_shown(kind) || hidden.contains(&(world, layer)) || left_out {
                continue;
            }
            let (Some(shape), Some((rot, pos))) = (body.shape(), body.transform()) else { continue };
            let at = Where { body, kind, layer, to_world: affine(rot, pos), local: affine([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], [0.0; 3]), instance: None };
            let mut surface_of = |shape: HknpShape| {
                let key = (shape, kind.style());
                seen.insert(key);
                let made = meshes.by_shape.entry(key).or_insert_with(|| mesh(shape, kind.style(), level_of_detail));
                made.surface.clone()
            };
            place(shape, at, &mut surface_of, &mut placed, 0);
        }
    }
    // Static placements are baked by the cell of their sphere's middle; what has a motion is drawn by itself. A cell is
    // made again when a placement joins or leaves it.
    let mut baked = vec![false; placed.len()];
    let mut instances_seen = FxHashSet::default();
    if meshes_drawn {
        for (n, p) in placed.iter().enumerate() {
            let Some(mesh) = meshes.by_shape.get(&(p.shape, p.kind.style())) else { continue };
            let Some(g) = mesh.groups.first() else { continue };
            let key = match p.instance {
                Some((compound, id)) => (compound.0, Some(id), p.shape),
                None => (p.body.0, None, p.shape),
            };
            instances_seen.insert(key);
            let cell_key = (p.kind, p.layer, cell_of(apply34(&p.to_world, g.center)));
            let was = meshes.instances.get(&key).copied();
            let stays = was.is_some_and(|w| w.matrix == p.to_world);
            // Dynamic and keyframed bodies are never baked: they are drawn from their body's transform at each draw. Static
            // ones are baked at once, and again where they are moved (an entry the editor moves).
            let bake = p.body.motion_type() == Some(MotionType::Static);
            // Where it was baked, if it was: left when it moved, changed cells or is no longer baked.
            if let Some(w) = was.filter(|w| w.baked && (!stays || w.cell != cell_key || !bake)) {
                if let Some(members) = meshes.members.get_mut(&w.cell) {
                    members.remove(&key);
                }
                dirty.insert(w.cell);
            }
            if bake && !was.is_some_and(|w| w.baked && w.cell == cell_key && stays) {
                meshes.members.entry(cell_key).or_default().insert(key, p.to_world);
                dirty.insert(cell_key);
            }
            meshes.instances.insert(key, Seen { matrix: p.to_world, cell: cell_key, baked: bake });
            baked[n] = bake;
        }
    }
    let gone: Vec<InstanceKey> = meshes.instances.keys().filter(|k| !instances_seen.contains(*k)).copied().collect();
    for key in gone {
        if let Some(w) = meshes.instances.remove(&key).filter(|w| w.baked) {
            if let Some(members) = meshes.members.get_mut(&w.cell) {
                members.remove(&key);
            }
            dirty.insert(w.cell);
        }
    }
    let mut new: Vec<MeshKey> = Vec::new();
    for key in dirty {
        let mut members: Vec<(InstanceKey, [f32; 12])> =
            meshes.members.get(&key).map_or(Vec::new(), |m| m.iter().map(|(k, m)| (*k, *m)).collect());
        if members.is_empty() {
            meshes.members.remove(&key);
            stale.extend(meshes.by_cell.remove(&key).map(|c| c.mesh));
            continue;
        }
        members.sort_by_key(|(k, _)| (k.0, k.1, k.2 .0));
        let made = cell_mesh(meshes, key, &members);
        stale.extend(meshes.by_cell.insert(key, Cell { mesh: made }).map(|c| c.mesh));
        new.push(MeshKey::Cell(key));
    }
    // Shapes drawn by themselves get their buffers the first time.
    for (n, p) in placed.iter().enumerate() {
        if meshes_drawn && !baked[n] {
            if let Some(m) = meshes.by_shape.get_mut(&(p.shape, p.kind.style())).filter(|m| !m.asked && !m.surface.edges.is_empty()) {
                m.asked = true;
                new.push(MeshKey::Shape(p.shape, p.kind.style()));
            }
        }
    }
    if !new.is_empty() {
        give_buffers(meshes, new);
    }
    let mut bodies: Vec<Drawn> = Vec::new();
    let mut lines = Vec::new();
    for (key, c) in &meshes.by_cell {
        let color = color_of(&layers, key.0, key.1);
        let origin = cell_origin(key.2);
        let Some(g) = c.mesh.groups.first() else { continue };
        if c.mesh.buffers.is_some() {
            let center = std::array::from_fn(|k| origin[k] + g.center[k]);
            bodies.push((MeshKey::Cell(*key), affine([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], origin), color, center, g.radius, None));
        }
    }
    for (n, p) in placed.iter().enumerate() {
        if baked[n] {
            continue;
        }
        let color = color_of(&layers, p.kind, p.layer);
        let m = &p.to_world;
        let Some(mesh) = meshes.by_shape.get(&(p.shape, p.kind.style())) else { continue };
        let Some(g) = mesh.groups.first() else { continue };
        if meshes_drawn {
            if mesh.buffers.is_some() {
                bodies.push((MeshKey::Shape(p.shape, p.kind.style()), *m, color, apply34(m, g.center), g.radius * stretch(m), Some((p.body, p.local))));
            }
        } else {
            let points: Vec<Vec3> = p.surface.vertices.iter().map(|&v| apply34(m, v)).collect();
            for &[a, b] in &p.surface.edges {
                lines.push((points[a as usize], points[b as usize], color));
            }
        }
    }
    if let Some((origin, direction)) = PICK_REQUEST.lock().unwrap().take() {
        // Against what is drawn, not by the world's own ray cast: that leaves out bodies which are still there, as the one
        // the player glides with once it is parked.
        let sphere_of = |p: &Placed| {
            let g = meshes.by_shape.get(&(p.shape, p.kind.style()))?.groups.first()?;
            Some((apply34(&p.to_world, g.center), g.radius * stretch(&p.to_world)))
        };
        let mut hit = hit_of(&placed, &sphere_of, origin, direction, &layers);
        if let Some(h) = &mut hit {
            let filter = h.body.rigid_body();
            h.kind = filter.and_then(|r| r.layer(h.world)).map(|l| roles.kind(h.body, h.world, l, &scenery));
            if h.world == 0 {
                let names = layer_table(config, Layers::SubEntity);
                h.sub_layer = filter.and_then(|r| r.sub_layer(0)).and_then(|s| names.get(s as usize)).map(|l| l.name.clone());
            }
            h.at_rest = h.body.motion_type() == Some(MotionType::Dynamic) && !h.body.active();
            if let Some(actor) = filter.and_then(|r| r.actor()).and_then(live_actor) {
                h.owner = h.owner.or_else(|| actor.map_entry());
                h.actor = Some((actor.0, actor.name().unwrap_or_default()));
            }
        }
        if crate::settings::get().log.log_picks {
            match &hit {
                Some(h) => println!(
                    "[pick] collision: {:?} {} / {:?} at {:.2} m, body {:#x} {:?}{}, actor {:x?}, entry {:x?}",
                    h.kind, h.layer, h.sub_layer, h.distance, h.body.0, h.body.motion_type(), if h.at_rest { " at rest" } else { "" }, h.actor, h.owner
                ),
                None => println!("[pick] collision: nothing met"),
            }
        }
        *PICK_RESULT.lock().unwrap() = Some(hit);
    }
    // The lists first, so nothing drawn names a mesh about to be retired; the old line list is freed after the lock.
    *BODIES.lock().unwrap() = bodies;
    let _old = std::mem::replace(&mut *LINES.lock().unwrap(), lines);
    let gone: Vec<(HknpShape, Style)> = meshes.by_shape.keys().filter(|s| !seen.contains(*s)).copied().collect();
    let mut gone: Vec<Mesh> = gone.iter().filter_map(|s| meshes.by_shape.remove(s)).collect();
    gone.extend(stale);
    meshes.retire_unused(gone);
    meshes.free_retired();
    let (heaps, bytes) = meshes.memory();
    log_memory(heaps, bytes);
    drop(guard);
    *LAYERS.lock().unwrap() = layers;
    for (shown, n) in KIND_COUNTS.iter().zip(counts) {
        shown.store(n, Ordering::Relaxed);
    }
    *KIND_COLORS.lock().unwrap() = colors.map(|mut of_kind| {
        of_kind.sort_by_key(|c| std::cmp::Reverse(c.1));
        of_kind.into_iter().map(|c| c.0).collect()
    });
}

/// `actor`, if it is one of the game's live actors.
fn live_actor(actor: u64) -> Option<crate::profile::engines::modulesystem::engine::actor::actor::Actor> {
    use crate::profile::engines::modulesystem::engine::actor::{actor::Actor, actor_mgr::ActorMgr};
    // SAFETY: refresh runs on the game's thread.
    ActorMgr::instance().filter(|m| unsafe { m.holds(actor) }).map(|_| Actor(actor))
}

/// The worlds' layer tables.
const LAYER_TABLES: [Layers; WORLDS] = [Layers::Entity, Layers::Sensor];

/// A layer table, read from the config once (again when the config is another).
fn layer_table(config: Option<PhiveConfig>, which: Layers) -> Vec<Layer> {
    static READ: Mutex<Vec<(u64, Layers, Vec<Layer>)>> = Mutex::new(Vec::new());
    let Some(config) = config else { return Vec::new() };
    let mut read = READ.lock().unwrap();
    read.retain(|r| r.0 == config.0);
    if let Some(r) = read.iter().find(|r| r.1 == which) {
        return r.2.clone();
    }
    let table = config.layers(which);
    read.push((config.0, which, table.clone()));
    table
}

/// Where a shape is being placed: whose body, and the matrix of the shape's space in the world.
#[derive(Clone, Copy)]
struct Where {
    body: HknpBody,
    kind: Kind,
    layer: u32,
    to_world: [f32; 12],
    local: [f32; 12],
    instance: Option<(HknpCompoundShape, u16)>,
}

/// Compounds nest this deep at most (static scenery is one level of instances).
const NESTING: u32 = 3;

/// The shapes `shape` is made of, each placed: a compound by its instances (the surface Havok builds of a compound would
/// be stale once an instance moves), anything else as itself.
fn place(shape: HknpShape, at: Where, surface_of: &mut dyn FnMut(HknpShape) -> Arc<Surface>, out: &mut Vec<Placed>, depth: u32) {
    if let Some(compound) = HknpCompoundShape::of(shape).filter(|_| depth < NESTING) {
        for i in compound.instances() {
            let t = &i.transform;
            let step = instance_matrix(t.rotation, t.translation, t.scale);
            let to_world = mul34(&at.to_world, &step);
            let local = mul34(&at.local, &step);
            let instance = at.instance.or(Some((compound, i.id)));
            place(i.shape, Where { to_world, local, instance, ..at }, surface_of, out, depth + 1);
        }
        return;
    }
    let surface = surface_of(shape);
    out.push(Placed { shape, surface, to_world: at.to_world, local: at.local, body: at.body, kind: at.kind, layer: at.layer, instance: at.instance });
}

/// The lines' width at the thickness set.
fn line_width() -> f32 {
    LINE_WIDTH * crate::gpu::line_thickness()
}

/// Whether there is something to draw in the layer named `layer`: in the world's, while collision is shown.
fn wants(layer: &str) -> bool {
    SHOW.load(Ordering::Relaxed) && is_world_layer(layer)
}

unsafe fn draw(d: &crate::profile::libs::gsys::model_scene::DebugDraw) {
    let Some((view, projection, _eye)) = d.view() else { return };
    {
        let lines = LINES.lock().unwrap();
        if !lines.is_empty() && DevTools::apply_line_state(d.ctx, false) && DevTools::begin_draw_imm(d.ctx, view, projection) {
            for (a, b, color) in lines.iter() {
                DevTools::draw_line_imm(d.ctx, a, b, color, line_width());
            }
        }
    }
    // In the order refresh locks them.
    let mut meshes = MESHES.lock().unwrap();
    let bodies = BODIES.lock().unwrap();
    let Some(meshes) = meshes.as_mut() else { return };
    if bodies.is_empty() || !DevTools::apply_line_state(d.ctx, false) || !DevTools::begin_draw_mesh(d.ctx, line_width()) {
        return;
    }
    let planes = frustum(&*view, &*projection);
    for (key, drawn, color, drawn_center, radius, follow) in bodies.iter() {
        let mut matrix = *drawn;
        let mut center = *drawn_center;
        if let Some((body, local)) = follow {
            if let Some((rot, pos)) = body.transform() {
                matrix = mul34(&affine(rot, pos), local);
                center = [0, 1, 2].map(|k| center[k] + matrix[k * 4 + 3] - drawn[k * 4 + 3]);
            }
        }
        let (matrix, center) = (&matrix, &center);
        if !in_view(&planes, *center, *radius) {
            continue;
        }
        if let Some((vertex_buffer, index_stream, _)) =
            meshes.mesh(*key).and_then(|m| m.buffers.as_mut()).and_then(|(v, i, b)| Some((v, i.get_mut(0)?, b)))
        {
            if !DevTools::draw_mesh(d.ctx, vertex_buffer, index_stream, matrix, view, projection, color) {
                return;
            }
        }
    }
}

/// The level of detail surfaces are built at.
pub(crate) fn level_of_detail() -> Option<u32> {
    AT.get().map(|at| at.level_of_detail)
}

/// What a version builds surfaces with.
pub struct At {
    /// The level of detail Phive's draw-shape thread builds surfaces at.
    pub level_of_detail: u32,
    /// The kinds the version's layers are for, by the names its config gives them; a sublayer's role comes before its
    /// layer's.
    pub roles: &'static [(Kind, Layers, &'static [&'static str])],
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
