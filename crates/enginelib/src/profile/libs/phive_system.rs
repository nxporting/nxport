// Phive's system: the physics of ModuleSystem games on Havok. It holds the config (phive_config) and the dynamics
// framework, whose two worlds each run an hknpWorld: world 0 the bodies, world 1 the sensors. The binary does not name
// these classes.

use crate::guest::memory::read_u64;
use crate::profile::given::Given;
use crate::profile::libs::hknp_world::HknpWorld;
use crate::profile::libs::phive_config::PhiveConfig;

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
}

pub static AT: Given<At> = Given::new();
