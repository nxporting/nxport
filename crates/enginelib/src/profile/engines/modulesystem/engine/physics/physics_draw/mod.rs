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

mod message;
pub use message::PhysicsDraw;

use std::collections::BTreeSet;

use rustc_hash::{FxHashMap as HashMap, FxHashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::profile::engines::modulesystem::editor::debug_draw;
use crate::profile::libs::agl::utl::dev_tools::DevTools;
use crate::profile::libs::agl::gpu_mem_block::GpuMemBlock;
use crate::profile::libs::agl::index_stream::{self, IndexStream};
use crate::profile::libs::agl::vertex_buffer::VertexBuffer;
use crate::profile::libs::hknp::compound_shape::HknpCompoundShape;
use crate::profile::libs::hknp::shape::{HknpShape, SurfaceGeometry};
use crate::profile::libs::hknp::world::{HknpBody, MotionType};
use crate::profile::libs::phive::config::{Layer, Layers, PhiveConfig};
use crate::profile::libs::phive::rigid_body::FilterInfo;
use crate::profile::libs::phive::static_compound::StaticCompoundSet;
use crate::profile::libs::phive::system::{PhiveSystem, WORLDS};
use crate::profile::libs::sead::exp_heap::ExpHeap;

type Vec3 = [f32; 3];

/// Immediate lines one pixel wide.
const LINE_WIDTH: f32 = 1.0;

/// How wide the cells placements are baked in are: the grain of rebuilding when something in a cell changes.
const BAKE_CELL: f32 = 64.0;

/// What a body is for.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Kind {
    /// The map sections' static compounds.
    Scenery,
    Static,
    Dynamic,
    Keyframed,
    Character,
    Helper,
    Target,
    Attack,
    Area,
    Chemical,
    Perception,
    /// A sensor in a layer the version gives no role.
    Sensor,
}

/// How a kind's lines are drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Style {
    Solid,
    Dashed,
    Dotted,
    /// Solid, without the edges between triangles of one plane.
    Outline,
}

impl Kind {
    pub const ALL: [Kind; 12] = [
        Kind::Scenery,
        Kind::Static,
        Kind::Dynamic,
        Kind::Keyframed,
        Kind::Character,
        Kind::Helper,
        Kind::Target,
        Kind::Attack,
        Kind::Area,
        Kind::Chemical,
        Kind::Perception,
        Kind::Sensor,
    ];

    /// Its world: the entities' or the sensors'.
    pub fn world(self) -> usize {
        usize::from(self >= Kind::Target)
    }

    /// Its colour, for layers the config gives none.
    pub fn color(self) -> [f32; 4] {
        let [r, g, b] = match self {
            Kind::Scenery => [0.55, 0.55, 0.55],
            Kind::Static => [0.85, 0.85, 0.85],
            Kind::Dynamic => [1.0, 0.8, 0.2],
            Kind::Keyframed => [0.4, 0.9, 0.4],
            Kind::Character => [1.0, 0.45, 0.8],
            Kind::Helper => [0.45, 0.55, 0.7],
            Kind::Target => [0.3, 0.7, 1.0],
            Kind::Attack => [1.0, 0.35, 0.15],
            Kind::Area => [0.7, 0.5, 1.0],
            Kind::Chemical => [0.2, 0.9, 0.8],
            Kind::Perception => [0.95, 0.95, 0.4],
            Kind::Sensor => [0.6, 0.7, 0.8],
        };
        [r, g, b, 1.0]
    }

    fn style(self) -> Style {
        match self {
            Kind::Scenery | Kind::Static | Kind::Dynamic | Kind::Character => Style::Solid,
            Kind::Keyframed => Style::Dashed,
            Kind::Area => Style::Outline,
            Kind::Helper | Kind::Target | Kind::Attack | Kind::Chemical | Kind::Perception | Kind::Sensor => Style::Dotted,
        }
    }

    fn bit(self) -> usize {
        1 << self as usize
    }
}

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
/// What to draw, made between frames: a mesh, its matrix (row-major 3x4), its colour, and the sphere (center, radius in
/// the world) around it.
static BODIES: Mutex<Vec<Drawn>> = Mutex::new(Vec::new());

/// A mesh, its matrix, colour, bounding sphere, and for what moves the body whose transform (then the matrix from the
/// body to the shape) it is drawn with: read again at each draw, as the game's step lands between refresh and draw.
type Drawn = (MeshKey, [f32; 12], [f32; 4], Vec3, f32, Option<(HknpBody, [f32; 12])>);
/// What to draw without a mesh program's data: lines in the world and their colour.
static LINES: Mutex<Vec<(Vec3, Vec3, [f32; 4])>> = Mutex::new(Vec::new());
/// Each world's layers (names, colours) and how many of its bodies are in each.
static LAYERS: Mutex<[Vec<(Layer, usize)>; WORLDS]> = Mutex::new([Vec::new(), Vec::new()]);

/// A shape's surface: its vertices, its triangles and their edges (each once, in their groups' order), in the shape's
/// space.
struct Surface {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    edges: Vec<[u32; 2]>,
}

impl Surface {
    /// Where its indices start in its block, and the block's bytes, with vertices of `stride` bytes.
    fn layout(&self, stride: usize) -> (usize, usize) {
        let index_start = (self.vertices.len() * stride).next_multiple_of(4);
        (index_start, index_start + 8 * self.edges.len())
    }
}

/// A shape's surface with its lines in groups and the sphere around each, and, once made, its buffers. Shapes Havok
/// builds no surface for, or whose memory could not be had, have no buffers.
struct Mesh {
    surface: Arc<Surface>,
    buffers: Option<(VertexBuffer, Vec<IndexStream>, GpuMemBlock)>,
    groups: Vec<Group>,
    /// The heap its block is in.
    heap: usize,
    /// Whether buffers were asked for (a shape gets them once something draws it by itself).
    asked: bool,
}

/// A mesh: a shape's, or a cell's.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MeshKey {
    Shape(HknpShape, Style),
    Cell(CellKey),
    /// A set of lines of another viewer (owner, id).
    Extra(u8, u64),
}

/// A cell of collision's lines: its kind, its layer and where it is.
type CellKey = (Kind, u32, [i32; 3]);

/// Placements that stayed put (scenery: compounds of instances, single bodies) are drawn by cell: the lines of every
/// placed shape in a cell baked into one mesh in the cell's space, made again when what is in the cell changes (a shape
/// added, gone or moved, as when the editor moves an entry).
struct Cell {
    mesh: Mesh,
}

/// Where a placed shape was when last seen, the cell it belongs in, and whether it is baked there.
#[derive(Clone, Copy)]
struct Seen {
    matrix: [f32; 12],
    cell: CellKey,
    baked: bool,
}

/// A shape placed: its compound and instance id, or its body; the shape.
type InstanceKey = (u64, Option<u16>, HknpShape);

/// Lines of a mesh: where they start among its edges, how many, and the sphere around them.
#[derive(Clone, Copy)]
struct Group {
    first: usize,
    count: usize,
    center: Vec3,
    radius: f32,
}

/// The meshes made, by shape and line style, with the cell their lines are grouped by, and the heaps their blocks are in (dropped
/// after the meshes); and what is no longer drawn but may still be in frames on their way to the GPU.
#[derive(Default)]
struct Meshes {
    by_shape: HashMap<(HknpShape, Style), Mesh>,
    by_cell: HashMap<CellKey, Cell>,
    /// Lines of other viewers: the mesh, where its space is in the world and its colour.
    extras: HashMap<(u8, u64), (Mesh, Vec3, [f32; 4])>,
    /// Where each placed shape was when last seen, and whether it is baked in a cell.
    instances: HashMap<InstanceKey, Seen>,
    /// The placements baked in each cell.
    members: HashMap<CellKey, HashMap<InstanceKey, [f32; 12]>>,
    heaps: HashMap<usize, ExpHeap>,
    next_heap: usize,
    retired: Vec<Retired>,
}

/// Meshes and heaps taken out of the drawing while frame `frame` was being drawn: freed once that frame is presented
/// (its draws submitted) and the GPU work submitted by then is complete.
struct Retired {
    /// Held until freed.
    _meshes: Vec<Mesh>,
    heaps: Vec<ExpHeap>,
    frame: u64,
    serial: Option<u64>,
}

impl Meshes {
    fn mesh(&mut self, key: MeshKey) -> Option<&mut Mesh> {
        match key {
            MeshKey::Shape(s, style) => self.by_shape.get_mut(&(s, style)),
            MeshKey::Cell(c) => self.by_cell.get_mut(&c).map(|c| &mut c.mesh),
            MeshKey::Extra(o, i) => self.extras.get_mut(&(o, i)).map(|e| &mut e.0),
        }
    }

    /// Forgets what was made of `shapes`: returns their meshes, and the cells they were baked in.
    fn forget(&mut self, shapes: &[HknpShape]) -> (Vec<Mesh>, FxHashSet<CellKey>) {
        let keys: Vec<(HknpShape, Style)> = self.by_shape.keys().filter(|k| shapes.contains(&k.0)).copied().collect();
        let meshes = keys.iter().filter_map(|k| self.by_shape.remove(k)).collect();
        let mut cells = FxHashSet::default();
        let placed: Vec<InstanceKey> = self.instances.keys().filter(|k| shapes.contains(&k.2)).copied().collect();
        for key in placed {
            let Some(was) = self.instances.remove(&key).filter(|w| w.baked) else { continue };
            if let Some(members) = self.members.get_mut(&was.cell) {
                members.remove(&key);
            }
            cells.insert(was.cell);
        }
        (meshes, cells)
    }

    /// Everything made for collision, taken out of the drawing.
    fn retire_all(&mut self) {
        let (by_shape, by_cell) = (std::mem::take(&mut self.by_shape), std::mem::take(&mut self.by_cell));
        self.instances.clear();
        self.members.clear();
        let meshes = by_shape.into_values().chain(by_cell.into_values().map(|c| c.mesh)).collect();
        self.retire_unused(meshes);
    }

    fn retire(&mut self, meshes: Vec<Mesh>, heaps: Vec<ExpHeap>) {
        if meshes.is_empty() && heaps.is_empty() {
            return;
        }
        let frame = crate::gpu::try_backend().map_or(0, |b| b.presented_frames());
        self.retired.push(Retired { _meshes: meshes, heaps, frame, serial: None });
    }

    /// Frees what retired whose frames are done with it.
    fn free_retired(&mut self) {
        let Some(backend) = crate::gpu::try_backend() else { return };
        for r in &mut self.retired {
            if r.serial.is_none() && backend.presented_frames() > r.frame {
                r.serial = Some(backend.submitted_serial());
            }
        }
        self.retired.retain(|r| !r.serial.is_some_and(|s| backend.wait_serial(s, 0)));
    }

    /// Retires `gone` and the heaps none of the meshes left use.
    fn retire_unused(&mut self, gone: Vec<Mesh>) {
        let used: BTreeSet<usize> = self
            .by_shape
            .values()
            .chain(self.by_cell.values().map(|c| &c.mesh))
            .chain(self.extras.values().map(|e| &e.0))
            .filter(|m| m.buffers.is_some())
            .map(|m| m.heap)
            .collect();
        let unused: Vec<usize> = self.heaps.keys().filter(|id| !used.contains(id)).copied().collect();
        let unused: Vec<ExpHeap> = unused.iter().filter_map(|id| self.heaps.remove(id)).collect();
        self.retire(gone, unused);
    }

    /// The heaps' bytes, retired ones included.
    fn memory(&self) -> (usize, u64) {
        let heaps = self.heaps.values().chain(self.retired.iter().flat_map(|r| &r.heaps));
        heaps.fold((0, 0), |(n, b), h| (n + 1, b + h.size()))
    }
}

// The game's objects live in memory of ours: the main thread makes and frees them between frames, the render thread
// draws them.
unsafe impl Send for Meshes {}

static MESHES: Mutex<Option<Meshes>> = Mutex::new(None);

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

/// What a click on collision found.
#[derive(Clone, Debug)]
pub struct Hit {
    pub point: Vec3,
    pub distance: f32,
    pub world: usize,
    pub kind: Option<Kind>,
    pub layer: String,
    /// Its sublayer, where the version's names are known.
    pub sub_layer: Option<String>,
    pub body: HknpBody,
    /// The compound and instance it is, where the body is a compound of instances (static scenery).
    pub instance: Option<(HknpCompoundShape, u16)>,
    /// The map entry it is of, where it has one: its PreActor.
    pub owner: Option<u64>,
    /// The live actor whose body it is, and that actor's type.
    pub actor: Option<(u64, String)>,
    /// A body that can move and is at rest.
    pub at_rest: bool,
}

static PICKING: AtomicBool = AtomicBool::new(false);
/// A ray asked for (origin, direction), and what it found once the next refresh has looked.
static PICK_REQUEST: Mutex<Option<(Vec3, Vec3)>> = Mutex::new(None);
static LAST_HIT: Mutex<Option<Hit>> = Mutex::new(None);
static PICK_RESULT: Mutex<Option<Option<Hit>>> = Mutex::new(None);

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
            crate::profile::game_thread::between_frames(refresh);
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
    /// The layers its layer hits, and the body's own filter info where it is a body.
    layers: u32,
    body: Option<FilterInfo>,
}

impl HitsOf {
    fn test(self) -> Option<Hits> {
        let world_of = |world| PhiveSystem::instance()?.dynamics_framework()?.world(world);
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
        Some(Hits { world, layer, layers: world_of(world)?.layers_hit(layer)?, body })
    }
}

impl Hits {
    fn takes(&self, world: usize, body: HknpBody) -> bool {
        world == self.world
            && body.rigid_body().and_then(|r| r.filter_info(world)).is_some_and(|other| match self.body {
                Some(info) => info.hits(&other, self.layers),
                None => self.layers >> (other.layer() & 0x1f) & 1 == 1 && other.takes_layer(self.layer),
            })
    }
}

pub fn hits_of() -> Option<HitsOf> {
    *HITS_OF.lock().unwrap()
}

pub fn set_hits_of(of: Option<HitsOf>) {
    *HITS_OF.lock().unwrap() = of;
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

/// The version's roles by layer index, looked up by the config's names.
struct Roles {
    sub_entity: Vec<Option<Kind>>,
    entity: Vec<Option<Kind>>,
    sensor: Vec<Option<Kind>>,
}

impl Roles {
    fn new(at: &At, config: Option<PhiveConfig>) -> Self {
        let of = |which: Layers| -> Vec<Option<Kind>> {
            let role = |name: &str| at.roles.iter().find(|(_, w, names)| *w == which && names.contains(&name)).map(|r| r.0);
            layer_table(config, which).iter().map(|l| role(&l.name)).collect()
        };
        Self { sub_entity: of(Layers::SubEntity), entity: of(Layers::Entity), sensor: of(Layers::Sensor) }
    }

    /// What `body` of world `world` is for: by its sublayer's or layer's role, else what it is made of and how it moves.
    fn kind(&self, body: HknpBody, world: usize, layer: u32, scenery: &FxHashSet<u64>) -> Kind {
        let role = |table: &[Option<Kind>], i: u32| table.get(i as usize).copied().flatten();
        if world != 0 {
            return role(&self.sensor, layer).unwrap_or(Kind::Sensor);
        }
        let sub_layer = body.rigid_body().and_then(|r| r.sub_layer(world));
        if let Some(k) = sub_layer.and_then(|s| role(&self.sub_entity, s)).or_else(|| role(&self.entity, layer)) {
            return k;
        }
        if body.shape().is_some_and(|s| scenery.contains(&s.0)) {
            return Kind::Scenery;
        }
        match body.motion_type() {
            Some(MotionType::Dynamic) => Kind::Dynamic,
            Some(MotionType::Keyframed) => Kind::Keyframed,
            _ => Kind::Static,
        }
    }
}

/// The compound shapes of the loaded map sections, looked up again when the sets are others.
fn scenery_shapes() -> Arc<FxHashSet<u64>> {
    static LAST: Mutex<Option<(Vec<(u64, u32)>, Arc<FxHashSet<u64>>)>> = Mutex::new(None);
    let sets = StaticCompoundSet::all();
    let ids: Vec<(u64, u32)> = sets.iter().map(|(s, id)| (s.0, *id)).collect();
    let mut last = LAST.lock().unwrap();
    if let Some((_, shapes)) = last.as_ref().filter(|l| l.0 == ids) {
        return shapes.clone();
    }
    let shapes: Arc<FxHashSet<u64>> = Arc::new(sets.iter().filter_map(|(s, _)| s.file()).flat_map(|f| f.shapes()).map(|s| s.0).collect());
    *last = Some((ids, shapes.clone()));
    shapes
}

/// A layer's colour, or its kind's where the config gives the layer none (black).
fn color_of(layers: &[Vec<(Layer, usize)>; WORLDS], kind: Kind, layer: u32) -> [f32; 4] {
    layers[kind.world()].get(layer as usize).map(|l| l.0.color).filter(|c| c[..3] != [0.0; 3]).unwrap_or(kind.color())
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
    let (Some(at), Some(system)) = (AT.get(), PhiveSystem::instance()) else { return };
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

/// A shape's surface as Havok builds it: the mesh (no buffers yet), one group of all its lines, in `style`.
fn mesh(shape: HknpShape, style: Style, level_of_detail: u32) -> Mesh {
    let SurfaceGeometry { mut vertices, triangles } = shape.build_surface_geometry(level_of_detail).unwrap_or_default();
    let mut edges: Vec<[u32; 2]> =
        triangles.iter().flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]]).map(|[a, b]| [a.min(b), a.max(b)]).collect();
    edges.sort_unstable();
    edges.dedup();
    let (center, radius) = sphere(vertices.iter().copied());
    match style {
        Style::Solid => {}
        Style::Dashed => edges = pieces(&mut vertices, &edges, radius / 10.0, 0.5),
        Style::Dotted => edges = pieces(&mut vertices, &edges, radius / 25.0, 0.3),
        Style::Outline => edges = outline(&vertices, &triangles, edges),
    }
    let groups = if edges.is_empty() { Vec::new() } else { vec![Group { first: 0, count: edges.len(), center, radius }] };
    Mesh { surface: Arc::new(Surface { vertices, triangles, edges }), buffers: None, groups, heap: 0, asked: false }
}

/// The pieces drawn of broken lines: each edge in whole periods near `period` long, the drawn `part` of each split over its
/// ends, so that corners stay closed. The pieces' ends are added to `vertices`.
fn pieces(vertices: &mut Vec<Vec3>, edges: &[[u32; 2]], period: f32, part: f32) -> Vec<[u32; 2]> {
    let mut out = Vec::new();
    for &[a, b] in edges {
        let (p, q) = (vertices[a as usize], vertices[b as usize]);
        let periods = if period > 0.0 { (dist2(p, q).sqrt() / period).round().max(1.0) } else { 1.0 };
        let mut at = |t: f32| {
            vertices.push(std::array::from_fn(|k| p[k] + (q[k] - p[k]) * t / periods));
            vertices.len() as u32 - 1
        };
        let half = part / 2.0;
        let mut from = a;
        for k in 0..periods as u32 {
            out.push([from, at(k as f32 + half)]);
            from = at((k + 1) as f32 - half);
        }
        out.push([from, b]);
    }
    out
}

/// The edges without those inside a flat face: between two triangles of one plane.
fn outline(vertices: &[Vec3], triangles: &[[u32; 3]], edges: Vec<[u32; 2]>) -> Vec<[u32; 2]> {
    /// How far from 1 the cosine between two normals may be from rounding.
    const FLAT: f32 = 1e-4;
    let mut sides: HashMap<[u32; 2], Vec<Vec3>> = HashMap::default();
    for t in triangles {
        let [a, b, c] = t.map(|i| vertices[i as usize]);
        let (u, v): (Vec3, Vec3) = (std::array::from_fn(|k| b[k] - a[k]), std::array::from_fn(|k| c[k] - a[k]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let length = dist2(n, [0.0; 3]).sqrt();
        if length > 0.0 {
            for [i, j] in [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]] {
                sides.entry([i.min(j), i.max(j)]).or_default().push(n.map(|x| x / length));
            }
        }
    }
    let flat = |e: &[u32; 2]| match sides.get(e).map(Vec::as_slice) {
        Some([m, n]) => (0..3).map(|k| m[k] * n[k]).sum::<f32>() > 1.0 - FLAT,
        _ => false,
    };
    edges.into_iter().filter(|e| !flat(e)).collect()
}

/// A sphere around points: the middle of their box and the farthest one's distance from it.
fn sphere(points: impl Iterator<Item = Vec3> + Clone) -> (Vec3, f32) {
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in points.clone() {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    if min[0] > max[0] {
        return ([0.0; 3], 0.0);
    }
    let center: Vec3 = std::array::from_fn(|k| (min[k] + max[k]) * 0.5);
    (center, points.map(|p| dist2(p, center)).fold(0.0f32, f32::max).sqrt())
}

/// The largest scale of a matrix (a sphere's radius grows with it).
fn stretch(m: &[f32; 12]) -> f32 {
    (0..3).map(|k| (0..3).map(|r| m[r * 4 + k] * m[r * 4 + k]).sum::<f32>().sqrt()).fold(0.0f32, f32::max)
}

fn cell_origin(c: [i32; 3]) -> Vec3 {
    std::array::from_fn(|k| (c[k] as f32 + 0.5) * BAKE_CELL)
}

/// The cell of a world position.
fn cell_of(p: Vec3) -> [i32; 3] {
    p.map(|v| (v / BAKE_CELL).floor() as i32)
}

/// A cell's mesh: the lines of `instances`, whole, in the cell's space, with their triangles (for programs that read
/// normals).
fn cell_mesh(meshes: &Meshes, cell: CellKey, instances: &[(InstanceKey, [f32; 12])]) -> Mesh {
    let origin = cell_origin(cell.2);
    let (mut vertices, mut triangles, mut edges) = (Vec::new(), Vec::new(), Vec::new());
    for (key, to_world) in instances {
        let Some(surface) = meshes.by_shape.get(&(key.2, cell.0.style())).map(|m| &m.surface) else { continue };
        let base = vertices.len() as u32;
        vertices.extend(surface.vertices.iter().map(|&v| {
            let p = apply34(to_world, v);
            std::array::from_fn(|k| p[k] - origin[k])
        }));
        edges.extend(surface.edges.iter().map(|e| e.map(|i| i + base)));
        triangles.extend(surface.triangles.iter().map(|t| t.map(|i| i + base)));
    }
    let (center, radius) = sphere(vertices.iter().copied());
    let groups = vec![Group { first: 0, count: edges.len(), center, radius }];
    Mesh { surface: Arc::new(Surface { vertices, triangles, edges }), buffers: None, groups, heap: 0, asked: true }
}

/// Buffers for the new meshes' lines, in one new heap of what their blocks need.
fn give_buffers(meshes: &mut Meshes, new: Vec<MeshKey>) {
    let Some(stride) = DevTools::mesh_vertex_layout().map(|l| l.stride) else { return };
    let new: Vec<(MeshKey, Arc<Surface>)> = new
        .into_iter()
        .filter_map(|k| Some((k, meshes.mesh(k)?.surface.clone())))
        .filter(|(_, s)| !s.edges.is_empty())
        .collect();
    let allocations =
        new.iter().enumerate().flat_map(|(i, (_, lines))| GpuMemBlock::heap_allocations(lines.layout(stride as usize).1 as u64, i == 0));
    let Some(heap) = ExpHeap::bytes_for(allocations).and_then(|size| ExpHeap::create(size, c"Collision")) else { return };
    let id = meshes.next_heap;
    meshes.next_heap += 1;
    let mut used = false;
    for (key, lines) in new {
        let groups = meshes.mesh(key).map_or(Vec::new(), |m| m.groups.clone());
        let buffers = buffers(heap.ptr(), &lines, &groups);
        if buffers.is_none() {
            println!("[!] Collision: no GPU memory for a mesh of {} lines", lines.edges.len());
        }
        if let Some(mesh) = meshes.mesh(key) {
            used |= buffers.is_some();
            mesh.buffers = buffers;
            mesh.heap = id;
        }
    }
    if used {
        meshes.heaps.insert(id, heap);
    }
}

/// A mesh's vertex buffer and an index stream per group in one block from `heap`: the vertices laid out as
/// DevTools::draw_mesh's program reads them, then two indices per edge.
fn buffers(heap: u64, lines: &Surface, groups: &[Group]) -> Option<(VertexBuffer, Vec<IndexStream>, GpuMemBlock)> {
    // The formats are the program's own vertices': draw_capsule's position is half floats in TotK 1.1.2, which hold a
    // shape's own coordinates to about 0.06 m at 100 m from its origin.
    let layout = DevTools::mesh_vertex_layout()?;
    let stride = layout.stride as usize;
    let attributes: Vec<(u32, usize, usize, usize)> = std::iter::once(layout.position)
        .chain(layout.normal)
        .map(|(format, offset)| {
            let (components, size) = crate::nvn::state::vertex_float_format(format)?;
            (components >= 3 && offset as usize + components * size <= stride).then_some((format, offset as usize, components, size))
        })
        .collect::<Option<_>>()?;
    let Surface { vertices, triangles, edges } = lines;
    // Normals where the program reads them: each vertex's triangles' normals, by area, made unit length.
    let normals = layout.normal.map(|_| {
        let mut n = vec![[0.0f32; 3]; vertices.len()];
        for t in triangles {
            let [a, b, c] = t.map(|i| vertices[i as usize]);
            let (u, v): (Vec3, Vec3) = (std::array::from_fn(|k| b[k] - a[k]), std::array::from_fn(|k| c[k] - a[k]));
            let face = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            for &i in t {
                for k in 0..3 {
                    n[i as usize][k] += face[k];
                }
            }
        }
        for v in &mut n {
            let length = dist2(*v, [0.0; 3]).sqrt();
            if length > 0.0 {
                *v = v.map(|x| x / length);
            }
        }
        n
    });
    let (index_start, bytes) = lines.layout(stride);
    let mut memory = GpuMemBlock::alloc(heap, bytes as u64)?;
    let vp = memory.cpu_ptr()?;
    let ip = vp + index_start as u64;
    // SAFETY: the block was allocated for these sizes.
    unsafe {
        let v = std::slice::from_raw_parts_mut(vp as *mut u8, vertices.len() * stride);
        v.fill(0);
        // In order: an attribute can start in an earlier one's unused components (Splatoon 3 1.0.0's dev_util reads
        // the normal from the position's fourth half float on).
        for (i, p) in vertices.iter().enumerate() {
            let values = [Some(*p), normals.as_ref().map(|n| n[i])];
            for (&(format, offset, components, size), value) in attributes.iter().zip(values.into_iter().flatten()) {
                let at = i * stride + offset;
                crate::nvn::state::vertex_float_encode(format, [value[0], value[1], value[2], 1.0], &mut v[at..at + components * size]);
            }
        }
        std::slice::from_raw_parts_mut(ip as *mut [u32; 2], edges.len()).copy_from_slice(edges);
    }
    let mut vertex_buffer = VertexBuffer::new()?;
    vertex_buffer.set_up_buffer(&memory.addr(0)?, stride as u64, (vertices.len() * stride) as u64);
    let mut index_streams = Vec::with_capacity(groups.len());
    for g in groups {
        let mut index_stream = IndexStream::new()?;
        let start = index_start + 8 * g.first;
        index_stream.set_up_stream(&memory.addr(start as u64)?, index_stream::FORMAT_U32, 2 * g.count as u64);
        index_stream.set_primitive(index_stream::PRIMITIVE_LINES);
        index_streams.push(index_stream);
    }
    Some((vertex_buffer, index_streams, memory))
}

/// Logs the heaps the meshes take when that changes.
fn log_memory(heaps: usize, bytes: u64) {
    static LOGGED: Mutex<(usize, u64)> = Mutex::new((0, 0));
    let mut logged = LOGGED.lock().unwrap();
    if *logged != (heaps, bytes) {
        *logged = (heaps, bytes);
        println!("[physics] collision meshes: {heaps} heaps, {} KiB", bytes / 1024);
    }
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

/// A 3x4 matrix by rows of a rotation (row-major 3x3) and a translation.
pub(crate) fn affine(rot: [f32; 9], pos: Vec3) -> [f32; 12] {
    std::array::from_fn(|k| if k % 4 == 3 { pos[k / 4] } else { rot[k / 4 * 3 + k % 4] })
}

/// An instance's transform as a matrix: scale, then the rotation (quaternion x, y, z, w), then the translation.
pub(crate) fn instance_matrix(q: [f32; 4], t: Vec3, s: Vec3) -> [f32; 12] {
    let [x, y, z, w] = q;
    let r = [
        1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w),
        2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w),
        2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y),
    ];
    std::array::from_fn(|k| if k % 4 == 3 { t[k / 4] } else { r[k / 4 * 3 + k % 4] * s[k % 4] })
}

pub(crate) fn mul34(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] {
    std::array::from_fn(|k| {
        let (r, c) = (k / 4, k % 4);
        (0..3).map(|j| a[r * 4 + j] * b[j * 4 + c]).sum::<f32>() + if c == 3 { a[r * 4 + 3] } else { 0.0 }
    })
}

pub(crate) fn apply34(m: &[f32; 12], p: Vec3) -> Vec3 {
    std::array::from_fn(|r| m[r * 4] * p[0] + m[r * 4 + 1] * p[1] + m[r * 4 + 2] * p[2] + m[r * 4 + 3])
}

/// The nearest collision triangle `direction` meets from `origin`, among what was placed (`sphere_of`: a sphere around it).
fn hit_of(placed: &[Placed], sphere_of: &dyn Fn(&Placed) -> Option<(Vec3, f32)>, origin: Vec3, direction: Vec3, layers: &[Vec<(Layer, usize)>; WORLDS]) -> Option<Hit> {
    let mut best: Option<(f32, &Placed)> = None;
    for p in placed {
        if !sphere_of(p).is_some_and(|(center, radius)| ray_meets_sphere(origin, direction, center, radius)) {
            continue;
        }
        let v: Vec<Vec3> = p.surface.vertices.iter().map(|&q| apply34(&p.to_world, q)).collect();
        for &[a, b, c] in &p.surface.triangles {
            if let Some(t) = ray_triangle(origin, direction, v[a as usize], v[b as usize], v[c as usize]) {
                if best.map_or(true, |(d, _)| t < d) {
                    best = Some((t, p));
                }
            }
        }
    }
    let (t, p) = best?;
    let distance = t * direction.iter().map(|v| v * v).sum::<f32>().sqrt();
    let layer = layers[p.kind.world()].get(p.layer as usize).map_or(String::new(), |l| l.0.name.clone());
    let owner = p.instance.and_then(|(shape, id)| {
        crate::profile::engines::modulesystem::engine::banc::placement_mgr::PlacementMgr::instance()?.of_static_collision(shape, id).map(|p| p.0)
    });
    Some(Hit {
        point: std::array::from_fn(|k| origin[k] + direction[k] * t),
        distance,
        world: p.kind.world(),
        kind: Some(p.kind),
        layer,
        sub_layer: None,
        body: p.body,
        instance: p.instance,
        owner,
        actor: None,
        at_rest: false,
    })
}

/// Whether the ray (direction not necessarily unit) comes within `radius` of `center`.
fn ray_meets_sphere(origin: Vec3, direction: Vec3, center: Vec3, radius: f32) -> bool {
    let to: Vec3 = std::array::from_fn(|k| center[k] - origin[k]);
    let dot = |a: Vec3, b: Vec3| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
    let along = (dot(to, direction) / dot(direction, direction)).max(0.0);
    dist2(to, direction.map(|d| d * along)) <= radius * radius
}

/// Moller-Trumbore: where along the ray (direction not necessarily unit) it meets the triangle, either side.
fn ray_triangle(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let sub = |p: Vec3, q: Vec3| -> Vec3 { [p[0] - q[0], p[1] - q[1], p[2] - q[2]] };
    let cross = |p: Vec3, q: Vec3| -> Vec3 { [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]] };
    let dot = |p: Vec3, q: Vec3| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let (e1, e2) = (sub(b, a), sub(c, a));
    let h = cross(d, e2);
    let det = dot(e1, h);
    if det.abs() < 1e-12 {
        return None;
    }
    let f = 1.0 / det;
    let s = sub(o, a);
    let u = f * dot(s, h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = f * dot(d, q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * dot(e2, q);
    (t > 0.0).then_some(t)
}

/// Whether a click picks collision rather than what is drawn.
pub fn picking() -> bool {
    PICKING.load(Ordering::Relaxed)
}

pub fn set_picking(on: bool) {
    PICKING.store(on, Ordering::Relaxed);
}

/// Asks which collision the ray meets; the answer comes with the next refresh (`take_hit`).
pub fn pick(origin: Vec3, direction: Vec3) {
    *PICK_RESULT.lock().unwrap() = None;
    *PICK_REQUEST.lock().unwrap() = Some((origin, direction));
}

/// The answer to the last `pick`, once there is one: None while it is not known, Some(None) for a ray that met nothing.
/// What it found is kept for `last_hit`.
pub fn take_hit() -> Option<Option<Hit>> {
    let found = PICK_RESULT.lock().unwrap().take()?;
    *LAST_HIT.lock().unwrap() = found.clone();
    Some(found)
}

/// What the last click on collision found.
pub fn last_hit() -> Option<Hit> {
    LAST_HIT.lock().unwrap().clone()
}

fn dist2(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

/// The lines' width at the thickness set.
fn line_width() -> f32 {
    LINE_WIDTH * crate::gpu::line_thickness()
}

/// Whether there is something to draw in the layer named `layer`: in the world's, while collision is shown.
fn wants(layer: &str) -> bool {
    SHOW.load(Ordering::Relaxed) && debug_draw::is_world_layer(layer)
}

unsafe fn draw(d: &crate::profile::libs::gsys::model_scene::DebugDraw) {
    let Some((view, projection, _eye)) = debug_draw::view(d) else { return };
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

/// The view volume's side planes (and the camera's front) in view space: rows of the projection that a point must be
/// on the inner side of (clip x, y within w, w ahead).
pub(crate) fn frustum(view: &[f32; 12], projection: &[f32; 16]) -> ([[f32; 4]; 5], [f32; 12]) {
    let row = |r: usize| -> [f32; 4] { std::array::from_fn(|c| projection[r * 4 + c]) };
    let (x, y, w) = (row(0), row(1), row(3));
    let add = |a: [f32; 4], b: [f32; 4], s: f32| -> [f32; 4] { std::array::from_fn(|c| a[c] * s + b[c]) };
    ([add(x, w, 1.0), add(x, w, -1.0), add(y, w, 1.0), add(y, w, -1.0), w], *view)
}

/// Whether a sphere (world center and radius) is not wholly outside the view volume.
pub(crate) fn in_view(planes: &([[f32; 4]; 5], [f32; 12]), center: Vec3, radius: f32) -> bool {
    let v = apply34(&planes.1, center);
    planes.0.iter().all(|p| {
        let length = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        p[0] * v[0] + p[1] * v[1] + p[2] * v[2] + p[3] >= -radius * length
    })
}

/// Lines other viewers keep: their points relative to `origin` (a place in the world) and the edges between them.
pub struct LineSet {
    pub origin: Vec3,
    pub vertices: Vec<Vec3>,
    pub edges: Vec<[u32; 2]>,
}

/// Makes the line sets of `owner` given (id, lines, colour) into meshes, replacing those with the same id, and frees the
/// owner's meshes whose id is neither given nor in `keep`. Run between frames.
pub fn retain_line_sets(owner: u8, sets: Vec<(u64, LineSet, [f32; 4])>, keep: &std::collections::HashSet<u64>) {
    let mut guard = MESHES.lock().unwrap();
    let meshes = guard.get_or_insert_with(Meshes::default);
    let mut gone = Vec::new();
    let ids: Vec<(u8, u64)> = meshes
        .extras
        .keys()
        .filter(|(o, id)| *o == owner && !keep.contains(id) && !sets.iter().any(|s| s.0 == *id))
        .copied()
        .collect();
    gone.extend(ids.iter().filter_map(|k| meshes.extras.remove(k)).map(|e| e.0));
    let mut new = Vec::new();
    for (id, set, color) in sets {
        gone.extend(meshes.extras.remove(&(owner, id)).map(|e| e.0));
        let (center, radius) = sphere(set.vertices.iter().copied());
        let groups = vec![Group { first: 0, count: set.edges.len(), center, radius }];
        let surface = Arc::new(Surface { vertices: set.vertices, triangles: Vec::new(), edges: set.edges });
        meshes.extras.insert((owner, id), (Mesh { surface, buffers: None, groups, heap: 0, asked: true }, set.origin, color));
        new.push(MeshKey::Extra(owner, id));
    }
    if !new.is_empty() {
        give_buffers(meshes, new);
    }
    meshes.retire_unused(gone);
    meshes.free_retired();
}

/// Draws the retained line sets of `owner` whose id `wanted` takes that are in the view, in the line state on top of the
/// scene or not.
pub unsafe fn draw_line_sets(ctx: u64, owner: u8, wanted: impl Fn(u64) -> bool, on_top: bool, view: *const [f32; 12], projection: *const [f32; 16]) {
    let mut guard = MESHES.lock().unwrap();
    let Some(meshes) = guard.as_mut() else { return };
    let planes = frustum(&*view, &*projection);
    let mut visible: Vec<((u8, u64), [f32; 12], [f32; 4])> = Vec::new();
    for (key, (mesh, origin, color)) in &meshes.extras {
        let Some(g) = mesh.groups.first().filter(|_| key.0 == owner && wanted(key.1) && mesh.buffers.is_some()) else { continue };
        let center = std::array::from_fn(|k| origin[k] + g.center[k]);
        if in_view(&planes, center, g.radius) {
            visible.push((*key, affine([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], *origin), *color));
        }
    }
    if visible.is_empty() || !DevTools::apply_line_state(ctx, on_top) || !DevTools::begin_draw_mesh(ctx, line_width()) {
        return;
    }
    for (key, matrix, color) in visible {
        if let Some((vertex_buffer, index_stream, _)) =
            meshes.extras.get_mut(&key).and_then(|e| e.0.buffers.as_mut()).and_then(|(v, i, b)| Some((v, i.get_mut(0)?, b)))
        {
            if !DevTools::draw_mesh(ctx, vertex_buffer, index_stream, &matrix, view, projection, &color) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_volume_holds_what_is_ahead() {
        // A camera at the origin looking down -z, 90 degrees wide and high.
        let view = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let projection = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, -0.2, 0.0, 0.0, -1.0, 0.0];
        let planes = frustum(&view, &projection);
        for center in [[0.0, 0.0, -10.0], [9.0, 0.0, -10.0], [-9.0, 0.0, -10.0], [0.0, 9.0, -10.0], [0.0, -9.0, -10.0], [10.5, 0.0, -10.0]] {
            assert!(in_view(&planes, center, 1.0), "{center:?}");
        }
        for center in [[0.0, 0.0, 10.0], [15.0, 0.0, -10.0], [-15.0, 0.0, -10.0], [0.0, 15.0, -10.0], [0.0, -15.0, -10.0]] {
            assert!(!in_view(&planes, center, 1.0), "{center:?}");
        }
    }

    #[test]
    fn rays_meet_spheres_ahead() {
        let (o, d) = ([0.0; 3], [0.0, 0.0, -2.0]);
        assert!(ray_meets_sphere(o, d, [0.9, 0.0, -10.0], 1.0));
        assert!(!ray_meets_sphere(o, d, [1.1, 0.0, -10.0], 1.0));
        assert!(!ray_meets_sphere(o, d, [0.0, 0.0, 10.0], 1.0));
        assert!(ray_meets_sphere(o, d, [0.0, 0.0, 0.5], 1.0));
    }

    #[test]
    fn broken_lines_keep_their_ends() {
        let mut v = vec![[0.0; 3], [1.0, 0.0, 0.0]];
        let e = pieces(&mut v, &[[0, 1]], 0.25, 0.5);
        assert_eq!(e.len(), 5);
        assert_eq!((e[0][0], e[4][1]), (0, 1));
        let drawn: f32 = e.iter().map(|p| v[p[1] as usize][0] - v[p[0] as usize][0]).sum();
        assert!((drawn - 0.5).abs() < 1e-5);
    }

    #[test]
    fn outline_drops_a_flat_faces_diagonal() {
        let v = [[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let t = [[0, 1, 2], [0, 2, 3], [0, 1, 4]];
        let e = outline(&v, &t, vec![[0, 1], [0, 2], [0, 3], [0, 4], [1, 2], [1, 4], [2, 3]]);
        assert_eq!(e, vec![[0, 1], [0, 3], [0, 4], [1, 2], [1, 4], [2, 3]]);
    }
}
