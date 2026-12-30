// hknpCompoundShape: Havok's shape made of instances of other shapes, each with its own transform, kept in a bounding
// tree. Static scenery collision is made of them (loaded in place from the map's .bphsc files).

use crate::guest::memory::{load, read_u32};
use crate::profile::given::Given;
use crate::profile::libs::hknp::shape::HknpShape;

/// An hknpCompoundShape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HknpCompoundShape(pub u64);

/// An instance's transform: rotation (quaternion x, y, z, w), translation, scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InstanceTransform {
    pub rotation: [f32; 4],
    pub translation: [f32; 3],
    pub scale: [f32; 3],
}

/// A compound's instance: where it is among the compound's instances, its transform and the shape it places.
#[derive(Clone, Copy)]
pub struct Instance {
    pub id: u16,
    pub transform: InstanceTransform,
    pub shape: HknpShape,
}

impl HknpCompoundShape {
    // Members.

    /// The compound `shape` is, by its class (the vtable every hknpCompoundShape of the version's builds shares).
    pub fn of(shape: HknpShape) -> Option<Self> {
        let at = AT.get()?;
        let main = crate::guest::loader::main_base() as u64;
        // SAFETY: a shape reached from a live body or instance.
        (unsafe { load::<u64>(shape.0) } == main + at.vtable).then_some(Self(shape.0))
    }

    /// Its instances in use: those with a shape that are switched on. The instance array is checked mapped once; the
    /// instances in it are then read as the game reads them.
    pub fn instances(&self) -> Vec<Instance> {
        let Some(at) = AT.get() else { return Vec::new() };
        let count = self.instance_count().unwrap_or(0).min(0x10000);
        if count == 0 {
            return Vec::new();
        }
        let Some(first) = self.instance(0) else { return Vec::new() };
        (0..count as u16)
            .filter_map(|id| {
                let r = first + u64::from(id) * at.instance_size;
                // SAFETY: in the array checked above.
                let (flags, rel): (u32, i64) = unsafe { (load(r + at.flags), load(r + at.shape)) };
                (flags & at.flag_enabled != 0 && rel != 0).then_some(())?;
                let shape = HknpShape((r + at.shape).wrapping_add(rel as u64));
                let f = |o: u64, n: usize| -> [f32; 4] { std::array::from_fn(|k| if k < n { unsafe { load::<f32>(r + o + 4 * k as u64) } } else { 0.0 }) };
                let (q, t, s) = (f(at.rotation, 4), f(at.translation, 3), f(at.scale, 3));
                let transform = InstanceTransform { rotation: q, translation: [t[0], t[1], t[2]], scale: [s[0], s[1], s[2]] };
                Some(Instance { id, transform, shape })
            })
            .collect()
    }

    /// How many instances it has room for (ids are below it).
    pub fn instance_count(&self) -> Option<u32> {
        // SAFETY: in a live compound.
        Some(unsafe { load(self.0 + AT.get()?.instance_count) })
    }

    /// Where instance `id` is.
    pub fn instance(&self, id: u16) -> Option<u64> {
        let at = AT.get()?;
        (u32::from(id) < self.instance_count()?).then_some(())?;
        // The instances are an hkRelArray: an offset from where it is kept.
        let array = self.0 + at.instances;
        // SAFETY: in a live compound.
        Some(array.wrapping_add(unsafe { load::<u64>(array) }) + u64::from(id) * at.instance_size)
    }

    pub fn instance_transform(&self, id: u16) -> Option<InstanceTransform> {
        let at = AT.get()?;
        let r = self.instance(id)?;
        let f = |o: u64| read_u32(r + o).map(f32::from_bits);
        Some(InstanceTransform {
            rotation: [f(at.rotation)?, f(at.rotation + 4)?, f(at.rotation + 8)?, f(at.rotation + 12)?],
            translation: [f(at.translation)?, f(at.translation + 4)?, f(at.translation + 8)?],
            scale: [f(at.scale)?, f(at.scale + 4)?, f(at.scale + 8)?],
        })
    }

    // Methods.

    /// updateInstances: instance `id` replaced by a copy of it with transform `t`; its leaf of the bounding tree, the
    /// cached bounds and the shape's mutation signal follow. On the thread that runs the world, at a frame boundary.
    pub fn update_instance(&self, id: u16, t: &InstanceTransform) -> bool {
        let Some(at) = AT.get() else { return false };
        let Some(r) = self.instance(id) else { return false };
        #[repr(C, align(16))]
        struct Instance([u8; 0x40]);
        let mut new = Instance([0; 0x40]);
        let size = (at.instance_size as usize).min(new.0.len());
        // SAFETY: the live instance, copied whole.
        unsafe { std::ptr::copy_nonoverlapping(r as *const u8, new.0.as_mut_ptr(), size) };
        let put = |new: &mut Instance, o: u64, v: &[f32]| {
            for (k, x) in v.iter().enumerate() {
                let o = o as usize + k * 4;
                new.0[o..o + 4].copy_from_slice(&x.to_le_bytes());
            }
        };
        put(&mut new, at.rotation, &t.rotation);
        put(&mut new, at.translation, &t.translation);
        put(&mut new, at.scale, &t.scale);
        // Its shape is an hkRelPtr, an offset from where it is kept: the copy's is from the copy.
        let s = at.shape as usize;
        let rel = i64::from_le_bytes(new.0[s..s + 8].try_into().unwrap());
        if rel != 0 {
            let target = (r + at.shape) as i64 + rel;
            let here = new.0.as_ptr() as i64 + at.shape as i64;
            new.0[s..s + 8].copy_from_slice(&(target - here).to_le_bytes());
        }
        let ids = [id];
        let base = crate::guest::loader::main_base() as u64;
        // SAFETY: the game's function, with a live compound and an instance of the same layout as its own.
        unsafe { crate::guest::call((base + at.update_instances) as usize, &[self.0, ids.as_ptr() as u64, 1, new.0.as_ptr() as u64]) };
        true
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// updateInstances(shape, const u16* ids, int count, const hknpShapeInstance* instances).
    pub update_instances: u64,
    /// The instances (hkRelArray), how many there is room for, and each one's size.
    pub instances: u64,
    pub instance_count: u64,
    pub instance_size: u64,
    /// An instance's rotation, translation, scale and shape (hkRelPtr).
    pub rotation: u64,
    pub translation: u64,
    pub scale: u64,
    pub shape: u64,
    /// An instance's flags, and the one that says it is switched on.
    pub flags: u64,
    pub flag_enabled: u32,
    /// What every hknpCompoundShape's first word is (main + offset).
    pub vtable: u64,
}

pub static AT: Given<At> = Given::new();
