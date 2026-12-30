// Phive's system: the physics of ModuleSystem games on Havok. It holds the config (phive_config) and the dynamics
// framework, whose two worlds each run an hknpWorld: world 0 the bodies, world 1 the sensors. The binary does not name
// these classes.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::Given;
use crate::profile::libs::hknp::world::HknpWorld;
use crate::profile::libs::phive::config::PhiveConfig;
use crate::profile::libs::phive::rigid_body::LAYER_MASK;

/// Phive's system.
#[derive(Clone, Copy, PartialEq)]
pub struct PhiveSystem(pub u64);

/// The dynamics framework ("Dynamics Framework[%s]").
#[derive(Clone, Copy, PartialEq)]
pub struct DynamicsFramework(pub u64);

/// One of the framework's worlds.
#[derive(Clone, Copy, PartialEq)]
pub struct PhiveWorld(pub u64);

/// The framework's worlds: the bodies, then the sensors.
pub const WORLDS: usize = 2;

impl PhiveSystem {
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

    /// The layers of this world (a bit each) that `layer` hits: its collision filter's mask for the layer.
    pub fn layers_hit(&self, layer: u32) -> Option<u32> {
        let filter = read_u64(self.0 + AT.get()?.filter?).filter(|&f| f != 0)?;
        (layer <= LAYER_MASK).then(|| read_u32(filter + FILTER_LAYER_MASKS + 4 * u64::from(layer)))?
    }
}

/// A collision filter's masks, one for each layer, as its test reads them (TotK 1.1.2: main+0x895b5c; Splatoon 3 1.0.0:
/// main+0x3b19308).
const FILTER_LAYER_MASKS: u64 = 0x10;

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
    pub filter: Option<u64>,
}

pub static AT: Given<At> = Given::new();
