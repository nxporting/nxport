// Phive's rigid bodies: what an hknpBody's user data points to. A body of the first world keeps its collision filter
// info in one holder, a sensor of the second world in another. FilterInfo is our name.

use crate::guest::memory::{load, read_u64};
use crate::profile::given::Given;
use crate::profile::libs::phive::system::WORLDS;

/// The filter info's layer and, above it, sublayer, as the filters take them out (TotK 1.1.2: main+0xc18398; Splatoon 3
/// 1.0.0: main+0x3b19798).
pub const LAYER_MASK: u32 = 0x3f;
const SUB_LAYER_SHIFT: u32 = 6;

/// A Phive rigid body (or sensor).
#[derive(Clone, Copy, PartialEq)]
pub struct RigidBody(pub u64);

impl RigidBody {
    // Members.

    /// Its collision filter info, as Phive's filter of world `world` reads it (a rigid body is reached from its live
    /// hknpBody, and read as the game reads it).
    pub fn collision_filter_info(&self, world: usize) -> Option<u32> {
        self.filter_info(world).map(|i| i.info())
    }

    /// What its world's collision filter tests it by.
    pub fn filter_info(&self, world: usize) -> Option<FilterInfo> {
        self.filter_info_at(world).map(FilterInfo)
    }

    fn filter_info_at(&self, world: usize) -> Option<u64> {
        let at = AT.get()?;
        let holder: u64 = unsafe { load(self.0 + *at.filter_info_holder.get(world)?) };
        (holder != 0).then_some(holder + at.filter_info)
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

/// A body's collision filter info: its layer and sublayer, and the layers and sublayers (a bit each) it lets itself hit. Read
/// while the body lives.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FilterInfo(pub u64);

impl FilterInfo {
    fn info(&self) -> u32 {
        // SAFETY: the info of a live body.
        unsafe { load(self.0) }
    }

    pub fn layer(&self) -> u32 {
        self.info() & LAYER_MASK
    }

    /// Whether it lets itself hit `layer`.
    pub fn takes_layer(&self, layer: u32) -> bool {
        // SAFETY: as in `info`.
        let layers: u32 = unsafe { load(self.0 + 4) };
        layers >> (layer & 0x1f) & 1 == 1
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
