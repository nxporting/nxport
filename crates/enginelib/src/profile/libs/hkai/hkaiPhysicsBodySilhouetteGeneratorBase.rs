// hkaiPhysicsBodySilhouetteGeneratorBase: a silhouette generator of Havok AI's world, a shape the world cuts out of the nav
// mesh sections it has loaded. The game makes one (of a class of its own that extends this one) for each object that blocks
// the mesh, from the object's collision. The world keeps a reference to a generator it was given; its cutter takes the faces
// the outline covers out of the loaded sections (the border lying where the world's cutter puts it, the game's own
// generators' too) and gives them back when the generator is taken out.

use crate::guest::memory::{read_u32, read_u64, write_f32, write_u32, write_u8};
use crate::profile::given::{in_main, Given};
use crate::profile::libs::hkai::world::HkaiWorld;

/// A generator in the world.
#[derive(Clone, Copy, PartialEq)]
pub struct HkaiPhysicsBodySilhouetteGeneratorBase(pub u64);

/// Where a version keeps what making one takes (main + offset where a function or global, else a member).
pub struct At {
    /// The global that points to the allocator the game's objects are made with: its first member allocates (null heap, a
    /// size, null).
    pub allocator: u64,
    /// The size of the game's physics-body generator, its constructor (generator, body or null, detail level), its setter of
    /// points and hull sizes (generator, points, points end, sizes, sizes end), its setter of orientation, position and a
    /// third vector (generator, three pointers to float4), the bounds over points (points, count, where), and the generator's
    /// virtual that takes a changed shape.
    pub size: u64,
    pub construct: u64,
    pub set_shape: u64,
    pub set_transform: u64,
    pub bounds_over: u64,
    pub shape_changed_slot: u64,
    /// hkaiWorld: adds a generator, removes one (world, generator); a referenced object's release.
    pub add: u64,
    pub remove: u64,
    pub release: u64,
    /// A generator's members: mask, flags (two bytes), bounds, whether they are fresh, the obstacle setting's flag and value
    /// and the member its value comes from, the extrusion, and the points array (pointer, then count after it).
    pub mask: u64,
    pub flags: u64,
    pub bounds: u64,
    pub fresh: u64,
    pub setting_flag: u64,
    pub setting_value: u64,
    pub setting_source: u64,
    pub extrusion: u64,
    pub points: u64,
    /// What the game's constructor of a static obstacle's generator writes: the extrusion, the mask and the flags.
    pub extrusion_value: f32,
    pub mask_value: u32,
    pub flags_value: u16,
    /// The world's array of generators (pointer, count after it).
    pub generators: u64,
}

pub static AT: Given<At> = Given::new();

/// The shape the game's generators of convex pieces hold: the points about their centre and the one hull's size.
fn hull_shape(points: &[[f32; 3]]) -> ([f32; 3], Vec<[f32; 4]>, Vec<u32>) {
    let centre: [f32; 3] = std::array::from_fn(|k| {
        let (lo, hi) = points.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[k]), hi.max(p[k])));
        (lo + hi) * 0.5
    });
    let local = points.iter().map(|p| [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2], 1.0]).collect();
    (centre, local, vec![points.len() as u32])
}

impl HkaiWorld {
    /// Makes a generator whose outline is the convex hull of `points` (world space), as the game makes one for a static
    /// obstacle without a body of its own, and gives it to the world, which holds the only reference afterwards.
    pub fn add_silhouette(&self, points: &[[f32; 3]]) -> Option<HkaiPhysicsBodySilhouetteGeneratorBase> {
        let at = AT.get()?;
        if points.len() < 4 {
            return None;
        }
        let allocator = read_u64(in_main(at.allocator as usize)).filter(|&a| a != 0)?;
        let allocate = read_u64(allocator).filter(|&f| f != 0)?;
        let size = at.size;
        // SAFETY: the game's allocator, called as its objects' creation does.
        let generator = unsafe { crate::guest::call(allocate as usize, &[0, &size as *const u64 as u64, 0]) };
        if generator == 0 {
            return None;
        }
        let (centre, local, sizes) = hull_shape(points);
        // SAFETY: the game's constructor and setters on the object just made; they copy the arrays.
        unsafe {
            crate::guest::call(in_main(at.construct as usize) as usize, &[generator, 0, u64::MAX]);
            let p = local.as_ptr() as u64;
            let s = sizes.as_ptr() as u64;
            crate::guest::call(in_main(at.set_shape as usize) as usize, &[generator, p, p + local.len() as u64 * 16, s, s + sizes.len() as u64 * 4]);
            let (rotation, position, third) = ([0.0f32, 0.0, 0.0, 1.0], [centre[0], centre[1], centre[2], 1.0], [0.0f32; 4]);
            crate::guest::call(in_main(at.set_transform as usize) as usize, &[generator, rotation.as_ptr() as u64, position.as_ptr() as u64, third.as_ptr() as u64]);
        }
        // What the game's constructor of a static obstacle's generator then sets.
        write_f32(generator + at.extrusion, at.extrusion_value);
        write_u32(generator + at.mask, at.mask_value);
        write_u8(generator + at.flags, at.flags_value as u8);
        write_u8(generator + at.flags + 1, (at.flags_value >> 8) as u8);
        write_u8(generator + at.setting_flag, 1);
        let value = crate::guest::memory::read_f32(generator + at.setting_source)?;
        write_f32(generator + at.setting_value, value);
        write_u8(generator + at.fresh, 1);
        let (ptr, count) = (read_u64(generator + at.points)?, read_u32(generator + at.points + 8)?);
        // SAFETY: the game's bounds routine over the generator's points, its virtual for a changed shape, the world's add (which
        // takes a reference), and the release of the reference the generator was made with.
        unsafe {
            crate::guest::call(in_main(at.bounds_over as usize) as usize, &[ptr, u64::from(count), generator + at.bounds]);
            crate::guest::call(crate::guest::memory::method(generator, at.shape_changed_slot)?, &[generator]);
            crate::guest::call(in_main(at.add as usize) as usize, &[self.0, generator]);
            crate::guest::call(in_main(at.release as usize) as usize, &[generator]);
        }
        Some(HkaiPhysicsBodySilhouetteGeneratorBase(generator))
    }

    /// Whether the world still holds the generator (it lets go of its generators when it goes).
    pub fn holds_silhouette(&self, s: HkaiPhysicsBodySilhouetteGeneratorBase) -> bool {
        let Some(at) = AT.get() else { return false };
        let (Some(array), Some(count)) = (read_u64(self.0 + at.generators), read_u32(self.0 + at.generators + 8)) else { return false };
        (0..u64::from(count)).any(|i| read_u64(array + i * 8) == Some(s.0))
    }

    /// Takes a generator the world holds out of it: the faces it cut come back when the world next steps.
    pub fn remove_silhouette(&self, s: HkaiPhysicsBodySilhouetteGeneratorBase) {
        if let Some(at) = AT.get() {
            if self.holds_silhouette(s) {
                // SAFETY: the game's removal, with a generator this world holds.
                unsafe { crate::guest::call(in_main(at.remove as usize) as usize, &[self.0, s.0]) };
            }
        }
    }
}
