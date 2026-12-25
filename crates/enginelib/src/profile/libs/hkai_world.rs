// hkaiWorld: Havok AI's world. Its streaming collection holds the nav mesh sections loaded (a dungeon's mesh, or a tile
// of a field's), each an hkaiNavMeshInstance: the section's mesh, the faces and edges cutting replaced or added, which
// faces are hidden, and where the section is. A face, edge or vertex index below the mesh's count is the mesh's own
// (or its replacement), above it one the instance owns; packed keys name a face as section and index.

use crate::guest::memory::{read_u32, read_u64, readable};
use crate::profile::given::Given;

/// An hkaiWorld.
#[derive(Clone, Copy, PartialEq)]
pub struct HkaiWorld(pub u64);

/// An hkaiNavMeshInstance: one loaded section.
#[derive(Clone, Copy, PartialEq)]
pub struct HkaiNavMeshInstance(pub u64);

/// A face as the instance has it: its edges (first index and count) and its first face data word.
#[derive(Clone, Copy)]
pub struct Face {
    pub start_edge: i32,
    pub num_edges: i16,
    pub data: Option<u32>,
}

/// An edge: its vertices and the face across it (a packed key; `None` on the mesh's boundary).
#[derive(Clone, Copy)]
pub struct Edge {
    pub a: i32,
    pub b: i32,
    pub opposite_face: Option<u32>,
}

/// An instance's mesh: faces (hidden ones left out), edges and vertices in the section's space, and its transform.
pub struct NavMesh {
    pub faces: Vec<Face>,
    pub edges: Vec<Option<Edge>>,
    pub vertices: Vec<[f32; 3]>,
    pub rotation: [f32; 9],
    pub translation: [f32; 3],
}

/// The face index bits of a packed key; the section index is above them.
pub const FACE_INDEX_BITS: u32 = 22;
/// The packed key of none.
const INVALID_KEY: u32 = u32::MAX;

impl HkaiWorld {
    /// The game's AI world: its holder is a global whose first member is the world.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        let holder = read_u64(crate::profile::given::in_main(at.holder as usize)).and_then(read_u64).filter(|&h| h != 0)?;
        read_u64(holder + at.holder_world).filter(|&w| w != 0).map(Self)
    }

    // Members.

    /// The sections loaded, by section index (the index packed keys carry).
    pub fn sections(&self) -> Vec<(u32, HkaiNavMeshInstance)> {
        let Some(at) = AT.get() else { return Vec::new() };
        let Some(collection) = read_u64(self.0 + at.streaming_collection).filter(|&c| c != 0) else { return Vec::new() };
        let (Some(infos), Some(count)) = (read_u64(collection + at.instances), read_u32(collection + at.instances + 8)) else {
            return Vec::new();
        };
        if count == 0 || !readable(infos, u64::from(count) * at.instance_info_size) {
            return Vec::new();
        }
        (0..count)
            .filter_map(|i| {
                let instance = read_u64(infos + u64::from(i) * at.instance_info_size + at.info_instance).filter(|&p| p != 0)?;
                Some((i, HkaiNavMeshInstance(instance)))
            })
            .collect()
    }
}

/// An hkArray's elements, when readable: pointer, then count.
fn array(at: u64, stride: u64) -> Option<(u64, usize)> {
    let (ptr, count) = (read_u64(at)?, read_u32(at + 8)? as usize);
    (count == 0 || readable(ptr, count as u64 * stride)).then_some((ptr, count))
}

/// A pointer and a separate count, when readable.
fn counted(ptr_at: u64, count_at: u64, stride: u64) -> Option<(u64, usize)> {
    let (ptr, count) = (read_u64(ptr_at)?, read_u32(count_at)? as i32);
    let count = count.max(0) as usize;
    (count == 0 || readable(ptr, count as u64 * stride)).then_some((ptr, count))
}

/// Element `i` of an array checked readable for `count`.
fn word(ptr: u64, count: usize, i: usize, stride: u64) -> Option<u64> {
    (i < count).then(|| ptr + i as u64 * stride)
}

/// A u32 inside an array checked readable (each array is checked once: these meshes have tens of thousands of faces).
fn at_u32(p: u64) -> u32 {
    // SAFETY: callers pass addresses inside arrays checked readable.
    unsafe { (p as *const u32).read_unaligned() }
}

impl HkaiNavMeshInstance {
    // Members.

    /// Its reference frame's transform: rotation (row-major 3x3) and translation.
    pub fn transform(&self) -> Option<([f32; 9], [f32; 3])> {
        let at = AT.get()?;
        let f = |o: u64| read_u32(self.0 + at.reference_frame + o).map(f32::from_bits);
        // hkTransform: three rotation columns, then the translation (each four floats).
        let mut rot = [0.0f32; 9];
        for c in 0..3u64 {
            for r in 0..3u64 {
                rot[(r * 3 + c) as usize] = f(c * 16 + r * 4)?;
            }
        }
        Some((rot, [f(48)?, f(52)?, f(56)?]))
    }

    /// Its original mesh's bounds (min, max), in the section's space.
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let at = AT.get()?;
        let mesh = read_u64(self.data()? + at.original_mesh).filter(|&m| m != 0)?;
        let f = |o: u64| read_u32(mesh + at.mesh_aabb + o).map(f32::from_bits);
        Some(([f(0)?, f(4)?, f(8)?], [f(16)?, f(20)?, f(24)?]))
    }

    /// Its instance data (behind a copy-on-write pointer).
    fn data(&self) -> Option<u64> {
        read_u64(self.0 + AT.get()?.instance_data).filter(|&d| d != 0)
    }

    /// Its faces, edges and vertices, read as Havok's instance accessors read them.
    pub fn nav_mesh(&self) -> Option<NavMesh> {
        let at = AT.get()?;
        let d = self.data()?;
        let (rotation, translation) = self.transform()?;
        let (orig_faces, n_faces) = counted(d + at.original_faces, d + at.num_original_faces, at.face_size)?;
        let (orig_edges, n_edges) = counted(d + at.original_edges, d + at.num_original_edges, at.edge_size)?;
        let (orig_vertices, n_vertices) = counted(d + at.original_vertices, d + at.num_original_vertices, 16)?;
        let stride = u64::from(read_u32(d + at.face_data_striding)?);
        let (face_map, face_map_n) = array(d + at.face_map, 4)?;
        let (edge_map, edge_map_n) = array(d + at.edge_map, 4)?;
        let (inst_faces, inst_faces_n) = array(d + at.instanced_faces, at.face_size)?;
        let (inst_edges, inst_edges_n) = array(d + at.instanced_edges, at.edge_size)?;
        let (owned_faces, owned_faces_n) = array(d + at.owned_faces, at.face_size)?;
        let (owned_edges, owned_edges_n) = array(d + at.owned_edges, at.edge_size)?;
        let (owned_vertices, owned_vertices_n) = array(d + at.owned_vertices, 16)?;
        let (flags, flags_n) = array(d + at.face_flags, 1)?;
        let orig_data = read_u64(d + at.original_face_data)?;
        let (inst_data, inst_data_n) = array(d + at.instanced_face_data, 4)?;
        let (owned_data, owned_data_n) = array(d + at.owned_face_data, 4)?;
        let orig_data_ok = stride > 0 && n_faces > 0 && readable(orig_data, n_faces as u64 * stride * 4);
        let read_i32 = |p: u64| Some(at_u32(p) as i32);
        // An original index's replacement: from the map when it has one, else the same index.
        let mapped = |map: u64, map_n: usize, i: usize| -> Option<i32> {
            if map_n == 0 {
                Some(i as i32)
            } else {
                read_i32(word(map, map_n, i, 4)?)
            }
        };
        let data_word = |base: u64, n: usize, i: usize| -> Option<u32> {
            (stride > 0).then_some(())?;
            Some(at_u32(word(base, n, i * stride as usize, 4)?))
        };
        let total_faces = n_faces + owned_faces_n;
        let mut faces = Vec::with_capacity(total_faces);
        for f in 0..total_faces {
            if let Some(p) = word(flags, flags_n, f, 1) {
                // SAFETY: inside the flags array, checked readable.
                if u32::from(unsafe { (p as *const u8).read() }) & at.face_hidden != 0 {
                    continue;
                }
            }
            let (face, data) = if f < n_faces {
                match mapped(face_map, face_map_n, f) {
                    Some(-1) => (word(orig_faces, n_faces, f, at.face_size), orig_data_ok.then(|| at_u32(orig_data + f as u64 * stride * 4))),
                    Some(i) if i >= 0 => (word(inst_faces, inst_faces_n, i as usize, at.face_size), data_word(inst_data, inst_data_n, i as usize)),
                    _ => (None, None),
                }
            } else {
                let i = f - n_faces;
                (word(owned_faces, owned_faces_n, i, at.face_size), data_word(owned_data, owned_data_n, i))
            };
            let Some(face) = face else { continue };
            let (Some(start_edge), Some(num_edges)) = (read_i32(face + at.face_start_edge), Some(at_u32(face + at.face_num_edges))) else { continue };
            faces.push(Face { start_edge, num_edges: num_edges as i16, data });
        }
        let total_edges = n_edges + owned_edges_n;
        let edges = (0..total_edges)
            .map(|e| {
                let edge = if e < n_edges {
                    match mapped(edge_map, edge_map_n, e)? {
                        -1 => word(orig_edges, n_edges, e, at.edge_size),
                        i if i >= 0 => word(inst_edges, inst_edges_n, i as usize, at.edge_size),
                        _ => None,
                    }
                } else {
                    word(owned_edges, owned_edges_n, e - n_edges, at.edge_size)
                }?;
                let opposite = at_u32(edge + at.edge_opposite_face);
                Some(Edge { a: read_i32(edge + at.edge_a)?, b: read_i32(edge + at.edge_b)?, opposite_face: (opposite != INVALID_KEY).then_some(opposite) })
            })
            .collect();
        let vertex = |p: u64| -> [f32; 3] {
            // SAFETY: inside an array checked readable.
            let v = unsafe { (p as *const [f32; 4]).read_unaligned() };
            [v[0], v[1], v[2]]
        };
        let vertices = (0..n_vertices)
            .map(|i| vertex(orig_vertices + i as u64 * 16))
            .chain((0..owned_vertices_n).map(|i| vertex(owned_vertices + i as u64 * 16)))
            .collect();
        Some(NavMesh { faces, edges, vertices, rotation, translation })
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The AI world's holder (a global pointer to it) and the world in it.
    pub holder: u64,
    pub holder_world: u64,
    /// hkaiWorld: its streaming collection. hkaiStreamingCollection: its instance infos (an array) and their size;
    /// an info's instance.
    pub streaming_collection: u64,
    pub instances: u64,
    pub instance_info_size: u64,
    pub info_instance: u64,
    /// hkaiNavMeshInstance: its instance data (a copy-on-write pointer), its reference frame (transform first).
    pub instance_data: u64,
    pub reference_frame: u64,
    /// hkaiNavMeshInstanceData: the original mesh's faces, edges, vertices (each pointer and count), face data and its
    /// striding, the original mesh; the edge and face maps to replacements; replaced faces and edges; owned faces,
    /// edges and vertices; face flags; replaced and owned face data.
    pub original_faces: u64,
    pub num_original_faces: u64,
    pub original_edges: u64,
    pub num_original_edges: u64,
    pub original_vertices: u64,
    pub num_original_vertices: u64,
    pub original_face_data: u64,
    pub face_data_striding: u64,
    pub original_mesh: u64,
    pub edge_map: u64,
    pub face_map: u64,
    pub instanced_faces: u64,
    pub instanced_edges: u64,
    pub owned_faces: u64,
    pub owned_edges: u64,
    pub owned_vertices: u64,
    pub face_flags: u64,
    pub instanced_face_data: u64,
    pub owned_face_data: u64,
    /// The face flag of a hidden face.
    pub face_hidden: u32,
    /// hkaiNavMesh: its bounds. hkaiNavMesh::Face: size, first edge, edge count. hkaiNavMesh::Edge: size, vertices, the
    /// face across it.
    pub mesh_aabb: u64,
    pub face_size: u64,
    pub face_start_edge: u64,
    pub face_num_edges: u64,
    pub edge_size: u64,
    pub edge_a: u64,
    pub edge_b: u64,
    pub edge_opposite_face: u64,
}

pub static AT: Given<At> = Given::new();
