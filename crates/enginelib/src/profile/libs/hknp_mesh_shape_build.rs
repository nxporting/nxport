// hknpMeshShape's builder: a shape made from triangles by Havok's own code, which the games keep (TotK makes a mesh of another
// shape's surface with it).

use crate::guest::memory::read_u64;
use crate::profile::given::Given;
use crate::profile::libs::hknp_shape::HknpShape;

/// What an hkGeometry has of its arrays: where one is and its count, twice (its capacity).
#[repr(C)]
struct Array {
    data: u64,
    count: i32,
    capacity: i32,
}

/// Makes a mesh shape of `triangles` (three of `vertices` and a material each: the shape's tag there), with the user
/// data of `was`. It has one reference, the caller's (`release`). On a thread of the game.
pub fn build(vertices: &[[f32; 4]], triangles: &[[u32; 4]], was: HknpShape) -> Option<HknpShape> {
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
    unsafe {
        crate::guest::call((main + at.info_ctor) as usize, &[info.0.as_mut_ptr() as u64, geometry.as_ptr() as u64, WITH_MATERIALS]);
        crate::guest::call_into((main + at.build) as usize, &raw mut shape as u64, &[info.0.as_ptr() as u64, options.as_ptr() as u64]);
    }
    if shape == 0 {
        return None;
    }
    let data = read_u64(was.0 + at.user_data)?;
    // SAFETY: a member of the shape just made, as main's caller sets it.
    unsafe { ((shape + at.user_data) as *mut u64).write(data) };
    Some(HknpShape(shape))
}

/// Makes the Phive shape that holds `was`, its user data, hold `now`: by it contacts and rays get from a body to its triangles.
/// False if it holds another. With the world between two steps.
pub fn hold(was: HknpShape, now: HknpShape) -> bool {
    let Some(at) = AT.get() else { return false };
    let holder = read_u64(was.0 + at.user_data).filter(|&h| h != 0);
    let Some(holder) = holder.filter(|&h| read_u64(h + at.held_shape) == Some(was.0)) else { return false };
    // SAFETY: the member that was just read; the shapes are alive.
    unsafe { ((holder + at.held_shape) as *mut u64).write(now.0) };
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
    /// In a shape.
    pub user_data: u64,
    /// In the Phive shape that is a shape's user data.
    pub held_shape: u64,
}

pub static AT: Given<At> = Given::new();
