// Phive's system: the physics of ModuleSystem games on Havok. It holds the config (phive_config) and the dynamics
// framework, whose two worlds each run an hknpWorld: world 0 the bodies, world 1 the sensors. The games
// name the framework; the system has the name of Breath of the Wild's, and PhiveWorld and CollisionFilter are ours.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::Given;
use crate::profile::libs::hknp::world::HknpWorld;
use crate::profile::libs::phive::config::PhiveConfig;
use crate::profile::libs::phive::rigid_body::{FilterInfo, LAYER_MASK};

/// Phive's system.
#[derive(Clone, Copy, PartialEq)]
pub struct System(pub u64);

/// The dynamics framework ("Dynamics Framework[%s]").
#[derive(Clone, Copy, PartialEq)]
pub struct DynamicsFramework(pub u64);

/// One of the framework's worlds.
#[derive(Clone, Copy, PartialEq)]
pub struct PhiveWorld(pub u64);

/// The framework's worlds: the bodies, then the sensors.
pub const WORLDS: usize = 2;

impl System {
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        read_u64(crate::profile::given::in_main(at.instance as usize)).and_then(read_u64).filter(|&s| s != 0).map(Self)
    }

    // Members.

    pub fn config(&self) -> Option<PhiveConfig> {
        read_u64(self.0 + AT.get()?.config).filter(|&c| c != 0).map(PhiveConfig)
    }

    pub fn dynamics_framework(&self) -> Option<DynamicsFramework> {
        read_u64(self.0 + AT.get()?.dynamics_framework).filter(|&f| f != 0).map(DynamicsFramework)
    }
}

impl DynamicsFramework {
    // Members.

    /// World `index` (0 bodies, 1 sensors), where the framework has it.
    pub fn world(&self, index: usize) -> Option<PhiveWorld> {
        (index < WORLDS).then_some(())?;
        read_u64(self.0 + AT.get()?.worlds + 8 * index as u64).filter(|&w| w != 0).map(PhiveWorld)
    }
}

impl PhiveWorld {
    // Members.

    pub fn hknp_world(&self) -> Option<HknpWorld> {
        read_u64(self.0 + AT.get()?.hknp_world).filter(|&w| w != 0).map(HknpWorld)
    }

    pub fn collision_filter(&self) -> Option<CollisionFilter> {
        read_u64(self.0 + AT.get()?.filter.as_ref()?.filter).filter(|&f| f != 0).map(CollisionFilter)
    }
}

/// A world's collision filter.
#[derive(Clone, Copy, PartialEq)]
pub struct CollisionFilter(pub u64);

impl CollisionFilter {
    /// Whether it lets two bodies hit each other: the game's own test, with the bodies' rules as its broad phase has them.
    pub fn hit(&self, a: FilterInfo, b: FilterInfo) -> bool {
        let Some(at) = AT.get().and_then(|at| at.filter.as_ref()) else { return false };
        // SAFETY: the game's test, which only reads: (filter, info, info, whether bodies of one group are tested by it).
        unsafe { crate::guest::call(crate::profile::given::in_main(at.hit) as usize, &[self.0, a.0, b.0, 1]) & 1 == 1 }
    }

    /// Whether `layer` hits `other`.
    pub fn layers_hit(&self, layer: u32, other: u32) -> bool {
        let mask = AT.get().and_then(|at| read_u32(self.0 + at.filter.as_ref()?.layers + 4 * u64::from(layer & LAYER_MASK)));
        mask.is_some_and(|m| m >> (other & 0x1f) & 1 == 1)
    }
}

/// Where a version keeps it (main + offset): a world's collision filter, its test of two bodies' infos, and its masks (one
/// for each layer: a bit for each it hits).
pub struct FilterAt {
    pub filter: u64,
    pub hit: usize,
    pub layers: u64,
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The system (a global pointer to it), its config and dynamics framework.
    pub instance: u64,
    pub config: u64,
    pub dynamics_framework: u64,
    /// The framework's worlds (one pointer each); a world's hknpWorld.
    pub worlds: u64,
    pub hknp_world: u64,
    /// A world's collision filter, where the version's is known.
    pub filter: Option<FilterAt>,
}

pub static AT: Given<At> = Given::new();
