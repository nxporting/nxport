// The collision viewer: the bodies of Phive's worlds near the camera as wireframes, run by the world layer's
// gsys::ModelScene::drawDebug next to debug_draw's drawer. Each shape's surface, as Havok builds it, is made once into a
// mesh of lines (a vertex buffer and index streams in one block of agl GPU memory), its lines grouped in cells as wide
// as the viewer's distance so a large shape's far parts are left out like far bodies; each group near the camera is
// drawn with its body's matrix, in the colour Phive's config gives its collision layer. The blocks come from sead heaps over memory the
// engine adds (as a development unit's extra memory): each refresh that meets new shapes makes one heap of what their
// blocks need, freed with the last of its shapes. Bodies (world 0) are shown, sensors (world 1) are not, until the
// editor says otherwise; layers can be hidden one by one.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use crate::profile::engines::modulesystem::editor::debug_draw;
use crate::profile::libs::agl_dev_tools::DevTools;
use crate::profile::libs::agl_gpu_mem_block::GpuMemBlock;
use crate::profile::libs::agl_index_stream::{self, IndexStream};
use crate::profile::libs::agl_vertex_buffer::VertexBuffer;
use crate::profile::libs::hknp_shape::{HknpShape, SurfaceGeometry};
use crate::profile::libs::phive_config::{Layer, Layers, PhiveConfig};
use crate::profile::libs::phive_system::{PhiveSystem, WORLDS};
use crate::profile::libs::sead_exp_heap::ExpHeap;

type Vec3 = [f32; 3];

/// How far from the camera collision is drawn at first (the editor's window changes it, up to debug_draw's distance).
const DEFAULT_DISTANCE: f32 = 25.0;

static SHOW: AtomicBool = AtomicBool::new(false);
/// How far from the camera collision is drawn (f32 bits).
static DISTANCE: AtomicU32 = AtomicU32::new(DEFAULT_DISTANCE.to_bits());
/// Which worlds are shown: the bodies, not the sensors.
static WORLD_SHOWN: [AtomicBool; WORLDS] = [AtomicBool::new(true), AtomicBool::new(false)];
/// Hidden layers (world, layer).
static HIDDEN: Mutex<BTreeSet<(usize, u32)>> = Mutex::new(BTreeSet::new());
/// Where the camera was when last drawn.
static EYE: Mutex<Option<Vec3>> = Mutex::new(None);
/// What to draw, made between frames: a body's shape, which of its line groups, its matrix (row-major 3x4) and its
/// colour.
static BODIES: Mutex<Vec<(HknpShape, usize, [f32; 12], [f32; 4])>> = Mutex::new(Vec::new());
/// Each world's layers (names, colours) and how many of its bodies are in each.
static LAYERS: Mutex<[Vec<(Layer, usize)>; WORLDS]> = Mutex::new([Vec::new(), Vec::new()]);


/// A shape's surface as a mesh of lines (each edge of its triangles once), in groups with the sphere around each, in
/// the shape's space. Shapes Havok builds no surface for, or whose memory could not be had, have no buffers.
struct Mesh {
    buffers: Option<(VertexBuffer, Vec<IndexStream>, GpuMemBlock)>,
    groups: Vec<Group>,
    /// The heap its block is in.
    heap: usize,
}

/// Lines of a mesh in one cell: where they start among its edges, how many, and the sphere around them.
#[derive(Clone, Copy)]
struct Group {
    first: usize,
    count: usize,
    center: Vec3,
    radius: f32,
}

/// The meshes made, by shape, with the cell their lines are grouped by, and the heaps their blocks are in (dropped
/// after the meshes); and what is no longer drawn but may still be in frames on their way to the GPU.
#[derive(Default)]
struct Meshes {
    by_shape: HashMap<HknpShape, Mesh>,
    cell: f32,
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


/// Adds the drawer to the model scenes' debug drawing.
pub fn install(addrs: At) {
    AT.give(addrs);
    crate::profile::libs::gsys::add_debug_drawer(crate::profile::libs::gsys::Drawer { wants, draw });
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

/// How far from the camera collision is drawn, and the farthest it can be.
pub fn distance() -> (f32, f32) {
    (f32::from_bits(DISTANCE.load(Ordering::Relaxed)), debug_draw::DRAW_DISTANCE)
}

pub fn set_distance(d: f32) {
    DISTANCE.store(d.clamp(0.0, debug_draw::DRAW_DISTANCE).to_bits(), Ordering::Relaxed);
}

pub fn world_shown(world: usize) -> bool {
    WORLD_SHOWN.get(world).is_some_and(|w| w.load(Ordering::Relaxed))
}

pub fn show_world(world: usize, on: bool) {
    if let Some(w) = WORLD_SHOWN.get(world) {
        w.store(on, Ordering::Relaxed);
    }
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
/// are left. Off: everything made is freed.
fn refresh() {
    if !SHOW.load(Ordering::Relaxed) {
        // The list first, so nothing drawn from now on names a retired mesh.
        BODIES.lock().unwrap().clear();
        let mut guard = MESHES.lock().unwrap();
        if let Some(meshes) = guard.as_mut() {
            let (by_shape, heaps) = (std::mem::take(&mut meshes.by_shape), std::mem::take(&mut meshes.heaps));
            meshes.retire(by_shape.into_values().collect(), heaps.into_values().collect());
            meshes.free_retired();
            let (heaps, bytes) = meshes.memory();
            log_memory(heaps, bytes);
            if meshes.retired.is_empty() {
                *guard = None;
            }
        }
        return;
    }
    let (Some(at), Some(system)) = (AT.get(), PhiveSystem::instance()) else { return };
    let Some(eye) = *EYE.lock().unwrap() else { return };
    let distance = distance().0;
    let config = system.config();
    let framework = system.dynamics_framework();
    let hidden = HIDDEN.lock().unwrap().clone();
    let mut candidates = Vec::new();
    let mut seen = BTreeSet::new();
    let mut new = Vec::new();
    let mut layers: [Vec<(Layer, usize)>; WORLDS] = [Vec::new(), Vec::new()];
    let mut guard = MESHES.lock().unwrap();
    let meshes = guard.get_or_insert_with(Meshes::default);
    // Lines are grouped by cells as wide as the distance: when it has changed and stays, everything is made again.
    static LAST_DISTANCE: AtomicU32 = AtomicU32::new(0);
    let settled = LAST_DISTANCE.swap(distance.to_bits(), Ordering::Relaxed) == distance.to_bits();
    if meshes.cell != distance && (settled || meshes.by_shape.is_empty()) {
        BODIES.lock().unwrap().clear();
        let (by_shape, heaps) = (std::mem::take(&mut meshes.by_shape), std::mem::take(&mut meshes.heaps));
        meshes.retire(by_shape.into_values().collect(), heaps.into_values().collect());
        meshes.cell = distance;
    }
    let cell = meshes.cell;
    for world in 0..WORLDS {
        layers[world] = layer_table(config, world).into_iter().map(|l| (l, 0)).collect();
        let Some(hknp) = framework.and_then(|f| f.world(world)).and_then(|w| w.hknp_world()) else { continue };
        for body in hknp.bodies() {
            let Some(layer) = body.rigid_body().and_then(|r| r.layer(world)) else { continue };
            if let Some(l) = layers[world].get_mut(layer as usize) {
                l.1 += 1;
            }
            if !world_shown(world) || hidden.contains(&(world, layer)) {
                continue;
            }
            let (Some(shape), Some((rot, pos))) = (body.shape(), body.transform()) else { continue };
            if seen.insert(shape.0) && !meshes.by_shape.contains_key(&shape) {
                let (mesh, lines) = mesh(shape, at.level_of_detail, cell);
                meshes.by_shape.insert(shape, mesh);
                new.extend(lines.map(|l| (shape, l)));
            }
            let color = layers[world].get(layer as usize).map_or([0.0, 0.0, 0.0, 1.0], |l| l.0.color);
            candidates.push((shape, rot, pos, color));
        }
    }
    if !new.is_empty() {
        give_buffers(meshes, new);
    }
    let mut bodies = Vec::new();
    for (shape, rot, pos, color) in candidates {
        let Some(mesh) = meshes.by_shape.get(&shape).filter(|m| m.buffers.is_some()) else { continue };
        let matrix: [f32; 12] = std::array::from_fn(|i| if i % 4 == 3 { pos[i / 4] } else { rot[(i / 4) * 3 + i % 4] });
        for (i, g) in mesh.groups.iter().enumerate() {
            let center: Vec3 = std::array::from_fn(|r| (0..3).map(|c| rot[r * 3 + c] * g.center[c]).sum::<f32>() + pos[r]);
            let reach = distance + g.radius;
            if dist2(center, eye) <= reach * reach {
                bodies.push((shape, i, matrix, color));
            }
        }
    }
    // The list first, so nothing drawn names a mesh about to be freed.
    *BODIES.lock().unwrap() = bodies;
    let gone: Vec<HknpShape> = meshes.by_shape.keys().filter(|s| !seen.contains(&s.0)).copied().collect();
    let gone: Vec<Mesh> = gone.iter().filter_map(|s| meshes.by_shape.remove(s)).collect();
    let used: BTreeSet<usize> = meshes.by_shape.values().filter(|m| m.buffers.is_some()).map(|m| m.heap).collect();
    let unused: Vec<usize> = meshes.heaps.keys().filter(|id| !used.contains(id)).copied().collect();
    let unused: Vec<ExpHeap> = unused.iter().filter_map(|id| meshes.heaps.remove(id)).collect();
    meshes.retire(gone, unused);
    meshes.free_retired();
    let (heaps, bytes) = meshes.memory();
    log_memory(heaps, bytes);
    drop(guard);
    *LAYERS.lock().unwrap() = layers;
}

/// A world's layer table, read from the config once (again when the config is another).
fn layer_table(config: Option<PhiveConfig>, world: usize) -> Vec<Layer> {
    static READ: Mutex<Option<(u64, [Vec<Layer>; WORLDS])>> = Mutex::new(None);
    let Some(config) = config else { return Vec::new() };
    let mut read = READ.lock().unwrap();
    if read.as_ref().is_none_or(|(c, _)| *c != config.0) {
        *read = Some((config.0, [config.layers(Layers::Entity), config.layers(Layers::Sensor)]));
    }
    read.as_ref().map_or(Vec::new(), |(_, t)| t[world].clone())
}

/// A shape's lines: its vertices and each edge's two indices, in their groups' order.
struct Lines {
    vertices: Vec<Vec3>,
    edges: Vec<[u32; 2]>,
}

impl Lines {
    /// Where its indices start in its block, and the block's bytes, with vertices of `stride` bytes.
    fn layout(&self, stride: usize) -> (usize, usize) {
        let index_start = (self.vertices.len() * stride).next_multiple_of(4);
        (index_start, index_start + 8 * self.edges.len())
    }
}

/// A shape's surface as Havok builds it: the mesh (no buffers yet) with its lines grouped by cells of `cell` metres,
/// and its lines, if it has any.
fn mesh(shape: HknpShape, level_of_detail: u32, cell: f32) -> (Mesh, Option<Lines>) {
    let SurfaceGeometry { vertices, triangles } = shape.build_surface_geometry(level_of_detail).unwrap_or_default();
    let mut edges: Vec<[u32; 2]> =
        triangles.iter().flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]]).map(|[a, b]| [a.min(b), a.max(b)]).collect();
    edges.sort_unstable();
    edges.dedup();
    // Each edge in the cell its middle is in.
    let cell = cell.max(f32::MIN_POSITIVE);
    let key = |[a, b]: [u32; 2]| -> [i32; 3] {
        let (p, q) = (vertices[a as usize], vertices[b as usize]);
        std::array::from_fn(|k| ((p[k] + q[k]) * 0.5 / cell).floor() as i32)
    };
    edges.sort_by_cached_key(|&e| key(e));
    let mut groups = Vec::new();
    let mut first = 0;
    while first < edges.len() {
        let k = key(edges[first]);
        let count = edges[first..].iter().take_while(|&&e| key(e) == k).count();
        let points = || edges[first..first + count].iter().flat_map(|e| e.iter().map(|&i| vertices[i as usize]));
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in points() {
            for k in 0..3 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
        }
        let center: Vec3 = std::array::from_fn(|k| (min[k] + max[k]) * 0.5);
        let radius = points().map(|p| dist2(p, center)).fold(0.0f32, f32::max).sqrt();
        groups.push(Group { first, count, center, radius });
        first += count;
    }
    let lines = (!edges.is_empty()).then_some(Lines { vertices, edges });
    (Mesh { buffers: None, groups, heap: 0 }, lines)
}

/// Buffers for the new shapes' lines, in one new heap of what their blocks need.
fn give_buffers(meshes: &mut Meshes, new: Vec<(HknpShape, Lines)>) {
    let Some((_, _, _, stride)) = DevTools::capsule_vertex_layout() else { return };
    let allocations =
        new.iter().enumerate().flat_map(|(i, (_, lines))| GpuMemBlock::heap_allocations(lines.layout(stride as usize).1 as u64, i == 0));
    let Some(heap) = ExpHeap::bytes_for(allocations).and_then(|size| ExpHeap::create(size, c"Collision")) else { return };
    let id = meshes.next_heap;
    meshes.next_heap += 1;
    let mut used = false;
    for (shape, lines) in new {
        let groups = meshes.by_shape.get(&shape).map_or(Vec::new(), |m| m.groups.clone());
        let buffers = buffers(heap.ptr(), &lines, &groups);
        if buffers.is_none() {
            println!("[!] Collision: no GPU memory for a shape of {} lines", lines.edges.len());
        }
        if let Some(mesh) = meshes.by_shape.get_mut(&shape) {
            used |= buffers.is_some();
            mesh.buffers = buffers;
            mesh.heap = id;
        }
    }
    if used {
        meshes.heaps.insert(id, heap);
    }
}

/// A mesh's vertex buffer and an index stream per group in one block from `heap`: the positions laid out as
/// DevTools::draw_mesh's program reads vertices, then two indices per edge.
fn buffers(heap: u64, lines: &Lines, groups: &[Group]) -> Option<(VertexBuffer, Vec<IndexStream>, GpuMemBlock)> {
    // The position's format is the one draw_capsule's vertices have: half floats in TotK 1.1.2, which hold a shape's
    // own coordinates to about 0.06 m at 100 m from its origin.
    let (_, format, offset, stride) = DevTools::capsule_vertex_layout()?;
    let (offset, stride) = (offset as usize, stride as usize);
    let (components, size) = crate::nvn::state::vertex_float_format(format)?;
    if components < 3 || offset + components * size > stride {
        return None;
    }
    let Lines { vertices, edges } = lines;
    let (index_start, bytes) = lines.layout(stride);
    let mut memory = GpuMemBlock::alloc(heap, bytes as u64)?;
    let vp = memory.cpu_ptr()?;
    let ip = vp + index_start as u64;
    // SAFETY: the block was allocated for these sizes.
    unsafe {
        let v = std::slice::from_raw_parts_mut(vp as *mut u8, vertices.len() * stride);
        v.fill(0);
        for (i, p) in vertices.iter().enumerate() {
            let at = i * stride + offset;
            crate::nvn::state::vertex_float_encode(format, [p[0], p[1], p[2], 1.0], &mut v[at..at + components * size]);
        }
        std::slice::from_raw_parts_mut(ip as *mut [u32; 2], edges.len()).copy_from_slice(edges);
    }
    let mut vertex_buffer = VertexBuffer::new()?;
    vertex_buffer.set_up_buffer(&memory.addr(0)?, stride as u64, (vertices.len() * stride) as u64);
    let mut index_streams = Vec::with_capacity(groups.len());
    for g in groups {
        let mut index_stream = IndexStream::new()?;
        let start = index_start + 8 * g.first;
        index_stream.set_up_stream(&memory.addr(start as u64)?, agl_index_stream::FORMAT_U32, 2 * g.count as u64);
        index_stream.set_primitive(agl_index_stream::PRIMITIVE_LINES);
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

fn dist2(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

/// Whether there is something to draw in the layer named `layer`: in the world's, while collision is shown.
fn wants(layer: &str) -> bool {
    SHOW.load(Ordering::Relaxed) && debug_draw::is_world_layer(layer)
}

unsafe fn draw(d: &crate::profile::libs::gsys::DebugDraw) {
    let Some((view, projection, eye)) = debug_draw::view(d) else { return };
    *EYE.lock().unwrap() = Some(eye);
    // In the order refresh locks them.
    let mut meshes = MESHES.lock().unwrap();
    let bodies = BODIES.lock().unwrap();
    let Some(meshes) = meshes.as_mut().map(|m| &mut m.by_shape) else { return };
    if bodies.is_empty() || !DevTools::apply_line_state(d.ctx, false) {
        return;
    }
    for (shape, group, matrix, color) in bodies.iter() {
        if let Some((vertex_buffer, index_stream, _)) =
            meshes.get_mut(shape).and_then(|m| m.buffers.as_mut()).and_then(|(v, i, b)| Some((v, i.get_mut(*group)?, b)))
        {
            if !DevTools::draw_mesh(d.ctx, vertex_buffer, index_stream, matrix, view, projection, color) {
                return;
            }
        }
    }
}

/// What a version builds surfaces with.
pub struct At {
    /// The level of detail Phive's draw-shape thread builds surfaces at.
    pub level_of_detail: u32,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
