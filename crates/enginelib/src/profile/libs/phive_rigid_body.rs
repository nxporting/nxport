// Phive's rigid bodies: what an hknpBody's user data points to. A body of the first world keeps its collision filter
// info in one holder, a sensor of the second world in another; in the info the low bits are the collision layer.

use crate::guest::memory::load;
use crate::profile::given::Given;
use crate::profile::libs::phive_system::WORLDS;

/// A Phive rigid body (or sensor).
#[derive(Clone, Copy, PartialEq)]
pub struct PhiveRigidBody(pub u64);

impl PhiveRigidBody {
    // Members.

    /// Its collision filter info, as Phive's filter of world `world` reads it (a rigid body is reached from its live
    /// hknpBody, and read as the game reads it).
    pub fn collision_filter_info(&self, world: usize) -> Option<u32> {
        let at = AT.get()?;
        let holder: u64 = unsafe { load(self.0 + *at.filter_info_holder.get(world)?) };
        (holder != 0).then(|| unsafe { load(holder + at.filter_info) })
    }

    /// Its collision layer (in its world's layer table).
    pub fn layer(&self, world: usize) -> Option<u32> {
        self.collision_filter_info(world).map(|i| i & AT.get().map_or(0, |a| a.layer_mask))
    }
}

/// Where a version keeps its members.
pub struct At {
    /// The holder of the collision filter info, per world, and the info in it; the info's layer bits.
    pub filter_info_holder: [u64; WORLDS],
    pub filter_info: u64,
    pub layer_mask: u32,
}

pub static AT: Given<At> = Given::new();
