// Phive's rigid bodies: what an hknpBody's user data points to. A body of the first world keeps its collision filter
// info in one holder, a sensor of the second world in another.

use crate::guest::memory::{load, read_u64};
use crate::profile::given::Given;
use crate::profile::libs::phive::system::WORLDS;

/// The filter info's layer and, above it, sublayer, as the filters take them out (TotK 1.1.2: main+0xc18398; Splatoon 3
/// 1.0.0: main+0x3b19798).
pub const LAYER_MASK: u32 = 0x3f;
const SUB_LAYER_SHIFT: u32 = 6;

/// A Phive rigid body (or sensor).
#[derive(Clone, Copy, PartialEq)]
pub struct PhiveRigidBody(pub u64);

impl PhiveRigidBody {
    // Members.

    /// Its collision filter info, as Phive's filter of world `world` reads it (a rigid body is reached from its live
    /// hknpBody, and read as the game reads it).
    pub fn collision_filter_info(&self, world: usize) -> Option<u32> {
        self.filter_info_word(world, 0)
    }

    /// What its world's collision filter tests it by.
    pub fn filter_info(&self, world: usize) -> Option<FilterInfo> {
        let word = |i: u64| self.filter_info_word(world, 4 * i);
        Some(FilterInfo { info: word(0)?, layers: word(1)?, sub_layers: word(2)? })
    }

    fn filter_info_word(&self, world: usize, offset: u64) -> Option<u32> {
        let at = AT.get()?;
        let holder: u64 = unsafe { load(self.0 + *at.filter_info_holder.get(world)?) };
        (holder != 0).then(|| unsafe { load(holder + at.filter_info + offset) })
    }

    /// The actor it says it is of, where the version's is known: to be looked up among the live ones (ActorMgr::holds)
    /// before it is used, as a body need not be an actor's.
    pub fn actor(&self) -> Option<u64> {
        let (holder, actor) = AT.get()?.actor?;
        read_u64(self.0 + holder).filter(|&h| h != 0).and_then(|h| read_u64(h + actor)).filter(|&a| a != 0)
    }

    /// Its collision layer (in its world's layer table).
    pub fn layer(&self, world: usize) -> Option<u32> {
        self.collision_filter_info(world).map(|i| i & LAYER_MASK)
    }

    /// Its collision sublayer (in its world's sublayer table).
    pub fn sub_layer(&self, world: usize) -> Option<u32> {
        self.collision_filter_info(world).map(|i| i >> SUB_LAYER_SHIFT & LAYER_MASK)
    }
}

/// A body's collision filter info: its layer and sublayer, and the layers and sublayers (a bit each) it lets itself hit.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FilterInfo {
    info: u32,
    layers: u32,
    sub_layers: u32,
}

impl FilterInfo {
    pub fn layer(&self) -> u32 {
        self.info & LAYER_MASK
    }

    /// Whether it lets itself hit `layer`.
    pub fn takes_layer(&self, layer: u32) -> bool {
        self.layers >> (layer & 0x1f) & 1 == 1
    }

    /// Whether the filter lets it hit `other`, its layer hitting `layers` (TotK 1.1.2: main+0x895b5c, without the rules for
    /// bodies of one group or id; Splatoon 3 1.0.0: main+0x3b19308).
    pub fn hits(&self, other: &FilterInfo, layers: u32) -> bool {
        let sub_layer = |f: &FilterInfo| f.info >> SUB_LAYER_SHIFT & 0x1f;
        let any_sub_layer = |f: &FilterInfo| f.info >> 16 & 0xf == 1;
        layers >> (other.layer() & 0x1f) & 1 == 1
            && self.takes_layer(other.layer())
            && other.takes_layer(self.layer())
            && (any_sub_layer(self)
                || any_sub_layer(other)
                || self.sub_layers >> sub_layer(other) & 1 == 1 && other.sub_layers >> sub_layer(self) & 1 == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_bodies_must_take_the_other() {
        let body = |layer: u32, sub: u32, layers: u32, sub_layers: u32| FilterInfo { info: layer | sub << SUB_LAYER_SHIFT, layers, sub_layers };
        let all = u32::MAX;
        let a = body(3, 1, all, all);
        assert!(a.hits(&body(7, 2, all, all), 1 << 7));
        assert!(!a.hits(&body(7, 2, all, all), 1 << 6));
        assert!(!a.hits(&body(7, 2, !(1 << 3), all), all));
        assert!(!a.hits(&body(7, 2, all, !(1 << 1)), all));
        // Bits 16-19 at 1: no sublayer test.
        let free = FilterInfo { info: 7 | 2 << SUB_LAYER_SHIFT | 1 << 16, layers: all, sub_layers: 0 };
        assert!(a.hits(&free, all));
    }
}

/// Where a version keeps its members.
pub struct At {
    /// The holder of the collision filter info, per world, and the info in it.
    pub filter_info_holder: [u64; WORLDS],
    pub filter_info: u64,
    /// What it keeps its actor in, and the actor in that.
    pub actor: Option<(u64, u64)>,
}

pub static AT: Given<At> = Given::new();
