// hknpMeshShape's builder: a shape made from triangles by Havok's own code, which the games keep (TotK makes a mesh of another
// shape's surface with it).

use crate::guest::memory::read_u64;
use crate::profile::given::Given;
use crate::profile::libs::hk::memory_router::with_own_heap;
use crate::profile::libs::hknp::shape::{allocate, HknpShape};

/// What an hkGeometry has of its arrays: where one is and its count, twice (its capacity).
#[repr(C)]
struct Array {
    data: u64,
    count: i32,
    capacity: i32,
}

/// Makes a mesh shape of `triangles` (three of `vertices` and a material each: the shape's tag there). It has one reference, the
/// caller's (`release`). On a thread of the game. The builder takes some 20 MB for a map section's ground, more than the
/// game's pool always has: it gets them elsewhere, and only the shape goes into the pool.
pub fn build(vertices: &[[f32; 4]], triangles: &[[u32; 4]]) -> Option<HknpShape> {
    let at = AT.get()?;
    let main = crate::guest::loader::main_base() as u64;
    let of = |data: u64, count: usize| Some(Array { data, count: count.try_into().ok()?, capacity: count.try_into().ok()? });
    // The builder's information takes the arrays from an hkGeometry, of which it reads nothing else.
    let mut geometry = [0u64; 8];
    for (member, array) in [
        (at.geometry_vertices, of(vertices.as_ptr() as u64, vertices.len())?),
        (at.geometry_triangles, of(triangles.as_ptr() as u64, triangles.len())?),
    ] {
        let i = member as usize / 8;
        geometry[i] = array.data;
        geometry[i + 1] = u64::from(array.count as u32) | u64::from(array.capacity as u32) << 32;
    }
    #[repr(C, align(16))]
    struct Info([u64; 16]);
    let mut info = Info([0; 16]);
    let options = [0u64; 2];
    let mut shape = 0u64;
    const WITH_MATERIALS: u64 = 1;
    // SAFETY: the information's own constructor on room of its size, then the builder, as main's one caller calls them; the
    // arrays stay to the end of the call.
    with_own_heap(|| unsafe {
        crate::guest::call((main + at.info_ctor) as usize, &[info.0.as_mut_ptr() as u64, geometry.as_ptr() as u64, WITH_MATERIALS]);
        crate::guest::call_into((main + at.build) as usize, &raw mut shape as u64, &[info.0.as_ptr() as u64, options.as_ptr() as u64]);
    })?;
    if shape == 0 {
        return None;
    }
    let made = HknpShape(shape);
    let copy = bytes(made).and_then(|bytes| {
        let copy = allocate(bytes.len() as u64)?;
        // SAFETY: a block of the shape's size. The shape is one block, whose arrays are at offsets in it.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), copy as *mut u8, bytes.len()) };
        Some(HknpShape(copy))
    });
    with_own_heap(|| made.release());
    copy
}

/// The bytes of a shape that was built: it and its arrays are one block, whose size it has.
pub fn bytes<'a>(shape: HknpShape) -> Option<&'a [u8]> {
    let size = read_u64(shape.0 + AT.get()?.size)?;
    // SAFETY: found readable; a shape does not change, and the caller has a reference to it.
    crate::guest::memory::all_readable(shape.0, size).then(|| unsafe { std::slice::from_raw_parts(shape.0 as *const u8, size as usize) })
}

/// Makes the Phive shape that holds `was`, its user data, hold `now`, whose user data it becomes: by it contacts and rays get
/// from a body to its triangles. It has the shape twice, once with a reference. False if it holds another. With the world
/// between two steps.
pub fn hold(was: HknpShape, now: HknpShape) -> bool {
    let Some(at) = AT.get() else { return false };
    let holder = read_u64(was.0 + at.user_data).filter(|&h| h != 0);
    let holds = |h: u64| [at.held_shape, at.referenced_shape].iter().all(|m| read_u64(h + m) == Some(was.0));
    let Some(holder) = holder.filter(|&h| holds(h)) else { return false };
    now.add_reference();
    // SAFETY: the members that were just read and the same one of `now`, as main's caller of the builder sets the two; the
    // shapes are alive.
    unsafe {
        ((now.0 + at.user_data) as *mut u64).write(holder);
        ((holder + at.held_shape) as *mut u64).write(now.0);
        ((holder + at.referenced_shape) as *mut u64).write(now.0);
    }
    was.release();
    true
}

/// Where a version keeps it (main + offset).
pub struct At {
    /// The constructor of the builder's information from an hkGeometry, and the builder.
    pub info_ctor: u64,
    pub build: u64,
    /// In an hkGeometry: its arrays.
    pub geometry_vertices: u64,
    pub geometry_triangles: u64,
    /// In a shape: the size of its block, and its user data.
    pub size: u64,
    pub user_data: u64,
    /// In the Phive shape that is a shape's user data: the shape, and again in the member that has a reference to it.
    pub held_shape: u64,
    pub referenced_shape: u64,
}

pub static AT: Given<At> = Given::new();
