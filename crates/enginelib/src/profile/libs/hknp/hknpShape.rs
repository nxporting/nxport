// hknpShape: the base of Havok's shapes. What a shape does is in a table of functions per shape type; among them the
// one that builds its surface as triangles (an hkGeometry), which Phive calls to make a shape drawable.

use crate::guest::memory::{read_u32, read_u64, readable};
use crate::profile::given::Given;

/// An hknpShape.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct HknpShape(pub u64);

/// A shape's surface: vertices and triangles (vertex indices) in the shape's space.
#[derive(Default)]
pub struct SurfaceGeometry {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl HknpShape {
    // Members.

    /// Its type, which picks its functions.
    pub fn shape_type(&self) -> Option<u8> {
        read_u32(self.0 + AT.get()?.shape_type).map(|t| t as u8)
    }

    // Added methods.

    /// Takes a reference to it (hkReferencedObject::addReference, which counts none for a shape in a file).
    pub fn add_reference(self) {
        if let Some(at) = AT.get().and_then(|at| at.add_reference) {
            // SAFETY: a live shape.
            unsafe { crate::guest::call(crate::guest::loader::main_base() + at as usize, &[self.0]) };
        }
    }

    /// Lets go of a reference to it (hkReferencedObject::removeReference).
    pub fn release(self) {
        if let Some(at) = AT.get() {
            // SAFETY: the caller's reference to a live shape.
            unsafe { crate::guest::call(crate::guest::loader::main_base() + at.remove_reference as usize, &[self.0]) };
        }
    }

    /// buildSurfaceGeometry, as Phive calls it to make a drawable of a shape: an hkGeometry made through Havok's
    /// allocator, filled by the shape type's function at level of detail `level_of_detail`, then released.
    pub fn build_surface_geometry(&self, level_of_detail: u32) -> Option<SurfaceGeometry> {
        let at = AT.get()?;
        let main = crate::guest::loader::main_base() as u64;
        let table = read_u64(main + at.shape_functions).and_then(read_u64).filter(|&t| t != 0)?;
        let build = read_u64(table + u64::from(self.shape_type()?) * at.shape_functions_size + at.build_surface_geometry)
            .filter(|&f| f != 0)?;
        let geometry = allocate(at.geometry_size)?;
        // SAFETY: hkGeometry's constructor on the memory just allocated for it.
        unsafe { crate::guest::call((main + at.geometry_ctor) as usize, &[geometry]) };
        // The build configuration, as Phive fills it (its other members unnamed: only their values are known).
        #[repr(C, align(16))]
        struct Config {
            level_of_detail: u32,
            m04: u32,
            m08: u64,
            m10: [u64; 2],
            m20: [f32; 4],
            m30: [u64; 4],
            m50: [f32; 4],
        }
        let config = Config { level_of_detail, m04: 0, m08: 0, m10: [1, 0], m20: [1.0; 4], m30: [0; 4], m50: [-1.0, 0.0, 0.0, 0.0] };
        // SAFETY: the shape type's own function, with a live shape and the geometry made for it.
        let result = unsafe { crate::guest::call(build as usize, &[self.0, &config as *const Config as u64, geometry, 0]) } as i32;
        let out = (result >= 0).then(|| read_geometry(geometry, at)).flatten();
        // SAFETY: the geometry's reference, released as the game releases it.
        unsafe { crate::guest::call((main + at.remove_reference) as usize, &[geometry]) };
        out
    }
}

/// A block of Havok's memory, as the game allocates one (the size by pointer).
pub fn allocate(mut size: u64) -> Option<u64> {
    let memory = read_u64(crate::guest::loader::main_base() as u64 + AT.get()?.memory).filter(|&m| m != 0)?;
    let alloc = read_u64(memory).filter(|&f| f != 0)?;
    // SAFETY: Havok's allocate, on a thread of the game.
    Some(unsafe { crate::guest::call(alloc as usize, &[0, &mut size as *mut u64 as u64, 0]) }).filter(|&block| block != 0)
}

/// An hkGeometry's arrays: vertices (four floats each) and triangles (three indices and a material each).
fn read_geometry(geometry: u64, at: &At) -> Option<SurfaceGeometry> {
    let (vertices, vertex_count) = (read_u64(geometry + at.geometry_vertices)?, read_u32(geometry + at.geometry_vertices + 8)?);
    let (triangles, triangle_count) = (read_u64(geometry + at.geometry_triangles)?, read_u32(geometry + at.geometry_triangles + 8)?);
    let (vn, tn) = (vertex_count as usize, triangle_count as usize);
    if (vn > 0 && !readable(vertices, vn as u64 * 16)) || (tn > 0 && !readable(triangles, tn as u64 * 16)) {
        return None;
    }
    // SAFETY: both arrays checked readable for their counts.
    let v = unsafe { std::slice::from_raw_parts(vertices as *const [f32; 4], vn) };
    let t = unsafe { std::slice::from_raw_parts(triangles as *const [u32; 4], tn) };
    Some(SurfaceGeometry {
        vertices: v.iter().map(|p| [p[0], p[1], p[2]]).collect(),
        triangles: t.iter().filter(|x| x[..3].iter().all(|&i| (i as usize) < vn)).map(|x| [x[0], x[1], x[2]]).collect(),
    })
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// A shape's type.
    pub shape_type: u64,
    /// The shape function table (a global pointer to it), its size per type, and buildSurfaceGeometry in it.
    pub shape_functions: u64,
    pub shape_functions_size: u64,
    pub build_surface_geometry: u64,
    /// Havok's memory functions (a global pointer to them; allocate first).
    pub memory: u64,
    /// hkGeometry: its size, constructor, arrays; hkReferencedObject::removeReference.
    pub geometry_size: u64,
    pub geometry_ctor: u64,
    pub geometry_vertices: u64,
    pub geometry_triangles: u64,
    pub remove_reference: u64,
    pub add_reference: Option<u64>,
}

pub static AT: Given<At> = Given::new();
