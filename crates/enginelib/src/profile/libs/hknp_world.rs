// hknpWorld: Havok's physics world. Its body manager keeps every body in one array, indexed by the low bits of a body
// id; a slot is in use while its body carries that id and is added to the world.

use crate::guest::memory::{read_u32, read_u64, readable};
use crate::profile::given::Given;
use crate::profile::libs::hknp_shape::HknpShape;
use crate::profile::libs::phive_rigid_body::PhiveRigidBody;

/// An hknpWorld.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HknpWorld(pub u64);

/// An hknpBody.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HknpBody(pub u64);

/// A body id's index bits.
const INDEX_BITS: u32 = 0xff_ffff;

impl HknpWorld {
    // Members.

    /// The bodies in use.
    pub fn bodies(&self) -> Vec<HknpBody> {
        let Some(at) = AT.get() else { return Vec::new() };
        let (Some(array), Some(count)) = (read_u64(self.0 + at.bodies), read_u32(self.0 + at.body_count)) else { return Vec::new() };
        if count == 0 || !readable(array, u64::from(count) * at.body_size) {
            return Vec::new();
        }
        (0..count)
            .filter_map(|i| {
                let b = HknpBody(array + u64::from(i) * at.body_size);
                (b.index()? & INDEX_BITS == i && b.added()).then_some(b)
            })
            .collect()
    }
}

impl HknpBody {
    // Members.

    /// Its id.
    pub fn index(&self) -> Option<u32> {
        read_u32(self.0 + AT.get()?.index)
    }

    /// Whether it is in the world.
    pub fn added(&self) -> bool {
        AT.get().and_then(|at| read_u32(self.0 + at.flags).map(|f| f & at.flags_added != 0)).unwrap_or(false)
    }

    /// Its transform: rotation (row-major 3x3) and translation.
    pub fn transform(&self) -> Option<([f32; 9], [f32; 3])> {
        let at = AT.get()?;
        let f = |o: u64| read_u32(self.0 + at.transform + o).map(f32::from_bits);
        // hkTransform: three rotation columns, then the translation (each four floats).
        let mut rot = [0.0f32; 9];
        for c in 0..3u64 {
            for r in 0..3u64 {
                rot[(r * 3 + c) as usize] = f(c * 16 + r * 4)?;
            }
        }
        Some((rot, [f(48)?, f(52)?, f(56)?]))
    }

    pub fn shape(&self) -> Option<HknpShape> {
        read_u64(self.0 + AT.get()?.shape).filter(|&s| s != 0).map(HknpShape)
    }

    /// What its user data points to: Phive's rigid body.
    pub fn rigid_body(&self) -> Option<PhiveRigidBody> {
        read_u64(self.0 + AT.get()?.user_data).filter(|&p| p != 0).map(PhiveRigidBody)
    }
}

/// Where a version keeps its members.
pub struct At {
    /// The world's body array and its count; a body's size.
    pub bodies: u64,
    pub body_count: u64,
    pub body_size: u64,
    /// A body's transform, id, flags (and the bits of being in the world), shape and user data.
    pub transform: u64,
    pub index: u64,
    pub flags: u64,
    pub flags_added: u32,
    pub shape: u64,
    pub user_data: u64,
}

pub static AT: Given<At> = Given::new();
