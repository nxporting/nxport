// The meshes the lines are drawn from: a shape's, and a cell's of the world with everything baked in it; their memory.

use crate::profile::libs::sead::math::vector::dist2;
use super::*;

/// How wide the cells placements are baked in are: the grain of rebuilding when something in a cell changes.
pub(super) const BAKE_CELL: f32 = 64.0;

/// A shape's surface: its vertices, its triangles and their edges (each once, in their groups' order), in the shape's
/// space.
pub(super) struct Surface {
    pub(super) vertices: Vec<Vec3>,
    pub(super) triangles: Vec<[u32; 3]>,
    pub(super) edges: Vec<[u32; 2]>,
}

impl Surface {
    /// Where its indices start in its block, and the block's bytes, with vertices of `stride` bytes.
    pub(super) fn layout(&self, stride: usize) -> (usize, usize) {
        let index_start = (self.vertices.len() * stride).next_multiple_of(4);
        (index_start, index_start + 8 * self.edges.len())
    }
}

/// A shape's surface with its lines in groups and the sphere around each, and, once made, its buffers. Shapes Havok
/// builds no surface for, or whose memory could not be had, have no buffers.
pub(super) struct Mesh {
    pub(super) surface: Arc<Surface>,
    pub(super) buffers: Option<(VertexBuffer, Vec<IndexStream>, GpuMemBlock)>,
    pub(super) groups: Vec<Group>,
    /// The heap its block is in.
    pub(super) heap: usize,
    /// Whether buffers were asked for (a shape gets them once something draws it by itself).
    pub(super) asked: bool,
}

/// A mesh: a shape's, or a cell's.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum MeshKey {
    Shape(HknpShape, Style),
    Cell(CellKey),
    /// A set of lines of another viewer (owner, id).
    Extra(u8, u64),
}

/// A cell of collision's lines: its kind, its layer and where it is.
pub(super) type CellKey = (Kind, u32, [i32; 3]);

/// Placements that stayed put (scenery: compounds of instances, single bodies) are drawn by cell: the lines of every
/// placed shape in a cell baked into one mesh in the cell's space, made again when what is in the cell changes (a shape
/// added, gone or moved, as when the editor moves an entry).
pub(super) struct Cell {
    pub(super) mesh: Mesh,
}

/// Where a placed shape was when last seen, the cell it belongs in, and whether it is baked there.
#[derive(Clone, Copy)]
pub(super) struct Seen {
    pub(super) matrix: [f32; 12],
    pub(super) cell: CellKey,
    pub(super) baked: bool,
}

/// A shape placed: its compound and instance id, or its body; the shape.
pub(super) type InstanceKey = (u64, Option<u16>, HknpShape);

/// Lines of a mesh: where they start among its edges, how many, and the sphere around them.
#[derive(Clone, Copy)]
pub(super) struct Group {
    pub(super) first: usize,
    pub(super) count: usize,
    pub(super) center: Vec3,
    pub(super) radius: f32,
}

/// The meshes made, by shape and line style, with the cell their lines are grouped by, and the heaps their blocks are in (dropped
/// after the meshes); and what is no longer drawn but may still be in frames on their way to the GPU.
#[derive(Default)]
pub(super) struct Meshes {
    pub(super) by_shape: HashMap<(HknpShape, Style), Mesh>,
    pub(super) by_cell: HashMap<CellKey, Cell>,
    /// Lines of other viewers: the mesh, where its space is in the world and its colour.
    pub(super) extras: HashMap<(u8, u64), (Mesh, Vec3, [f32; 4])>,
    /// Where each placed shape was when last seen, and whether it is baked in a cell.
    pub(super) instances: HashMap<InstanceKey, Seen>,
    /// The placements baked in each cell.
    pub(super) members: HashMap<CellKey, HashMap<InstanceKey, [f32; 12]>>,
    pub(super) heaps: HashMap<usize, ExpHeap>,
    pub(super) next_heap: usize,
    pub(super) retired: Vec<Retired>,
}

/// Meshes and heaps taken out of the drawing while frame `frame` was being drawn: freed once that frame is presented
/// (its draws submitted) and the GPU work submitted by then is complete.
pub(super) struct Retired {
    /// Held until freed.
    pub(super) _meshes: Vec<Mesh>,
    pub(super) heaps: Vec<ExpHeap>,
    pub(super) frame: u64,
    pub(super) serial: Option<u64>,
}

impl Meshes {
    pub(super) fn mesh(&mut self, key: MeshKey) -> Option<&mut Mesh> {
        match key {
            MeshKey::Shape(s, style) => self.by_shape.get_mut(&(s, style)),
            MeshKey::Cell(c) => self.by_cell.get_mut(&c).map(|c| &mut c.mesh),
            MeshKey::Extra(o, i) => self.extras.get_mut(&(o, i)).map(|e| &mut e.0),
        }
    }

    /// Forgets what was made of `shapes`: returns their meshes, and the cells they were baked in.
    pub(super) fn forget(&mut self, shapes: &[HknpShape]) -> (Vec<Mesh>, FxHashSet<CellKey>) {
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
    pub(super) fn retire_all(&mut self) {
        let (by_shape, by_cell) = (std::mem::take(&mut self.by_shape), std::mem::take(&mut self.by_cell));
        self.instances.clear();
        self.members.clear();
        let meshes = by_shape.into_values().chain(by_cell.into_values().map(|c| c.mesh)).collect();
        self.retire_unused(meshes);
    }

    pub(super) fn retire(&mut self, meshes: Vec<Mesh>, heaps: Vec<ExpHeap>) {
        if meshes.is_empty() && heaps.is_empty() {
            return;
        }
        let frame = crate::gpu::try_backend().map_or(0, |b| b.presented_frames());
        self.retired.push(Retired { _meshes: meshes, heaps, frame, serial: None });
    }

    /// Frees what retired whose frames are done with it.
    pub(super) fn free_retired(&mut self) {
        let Some(backend) = crate::gpu::try_backend() else { return };
        for r in &mut self.retired {
            if r.serial.is_none() && backend.presented_frames() > r.frame {
                r.serial = Some(backend.submitted_serial());
            }
        }
        self.retired.retain(|r| !r.serial.is_some_and(|s| backend.wait_serial(s, 0)));
    }

    /// Retires `gone` and the heaps none of the meshes left use.
    pub(super) fn retire_unused(&mut self, gone: Vec<Mesh>) {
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
    pub(super) fn memory(&self) -> (usize, u64) {
        let heaps = self.heaps.values().chain(self.retired.iter().flat_map(|r| &r.heaps));
        heaps.fold((0, 0), |(n, b), h| (n + 1, b + h.size()))
    }
}

unsafe impl Send for Meshes {}

pub(super) static MESHES: Mutex<Option<Meshes>> = Mutex::new(None);

/// A shape's surface as Havok builds it: the mesh (no buffers yet), one group of all its lines, in `style`.
pub(super) fn mesh(shape: HknpShape, style: Style, level_of_detail: u32) -> Mesh {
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
pub(super) fn pieces(vertices: &mut Vec<Vec3>, edges: &[[u32; 2]], period: f32, part: f32) -> Vec<[u32; 2]> {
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
pub(super) fn outline(vertices: &[Vec3], triangles: &[[u32; 3]], edges: Vec<[u32; 2]>) -> Vec<[u32; 2]> {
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
pub(super) fn sphere(points: impl Iterator<Item = Vec3> + Clone) -> (Vec3, f32) {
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
pub(super) fn stretch(m: &[f32; 12]) -> f32 {
    (0..3).map(|k| (0..3).map(|r| m[r * 4 + k] * m[r * 4 + k]).sum::<f32>().sqrt()).fold(0.0f32, f32::max)
}

pub(super) fn cell_origin(c: [i32; 3]) -> Vec3 {
    std::array::from_fn(|k| (c[k] as f32 + 0.5) * BAKE_CELL)
}

/// The cell of a world position.
pub(super) fn cell_of(p: Vec3) -> [i32; 3] {
    p.map(|v| (v / BAKE_CELL).floor() as i32)
}

/// A cell's mesh: the lines of `instances`, whole, in the cell's space, with their triangles (for programs that read
/// normals).
pub(super) fn cell_mesh(meshes: &Meshes, cell: CellKey, instances: &[(InstanceKey, [f32; 12])]) -> Mesh {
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
pub(super) fn give_buffers(meshes: &mut Meshes, new: Vec<MeshKey>) {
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
pub(super) fn buffers(heap: u64, lines: &Surface, groups: &[Group]) -> Option<(VertexBuffer, Vec<IndexStream>, GpuMemBlock)> {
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
pub(super) fn log_memory(heaps: usize, bytes: u64) {
    static LOGGED: Mutex<(usize, u64)> = Mutex::new((0, 0));
    let mut logged = LOGGED.lock().unwrap();
    if *logged != (heaps, bytes) {
        *logged = (heaps, bytes);
        println!("[physics] collision meshes: {heaps} heaps, {} KiB", bytes / 1024);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
