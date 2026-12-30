// NavMeshMgr: loads the nav mesh files of the field or stage into the AI world, for a field the tiles around its centre.
// What else the world holds, objects made for themselves (DynamicNavMesh).

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::Given;
use crate::profile::libs::hkai::world::HkaiNavMeshInstance;

/// NavMeshMgr.
#[derive(Clone, Copy, PartialEq)]
pub struct NavMeshMgr(pub u64);

/// What the meshes it loads are.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Files {
    /// Tiles of a field, some around its centre.
    Tiles,
    /// The one of a stage.
    Stage,
}

impl NavMeshMgr {
    /// The game's. On the game's thread.
    pub fn instance() -> Option<Self> {
        (AT.get()?.instance)().map(Self)
    }

    // Members.

    /// What it loads, and the instances in the AI world of what is loaded.
    pub fn loaded(&self) -> Option<(Files, Vec<HkaiNavMeshInstance>)> {
        let at = AT.get()?;
        let (files, slots) = match read_u32(self.0 + at.files)? {
            1 => (Files::Tiles, at.tile_slots),
            2 => (Files::Stage, 1),
            _ => return None,
        };
        let instance = |slot: u64| {
            let mesh = read_u64(self.0 + at.slots + slot * at.slot_size + at.slot_mesh).filter(|&m| m != 0)?;
            read_u64(mesh + at.mesh_instance).filter(|&i| i != 0).map(HkaiNavMeshInstance)
        };
        Some((files, (0..slots).filter_map(instance).collect()))
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The game's manager.
    pub instance: fn() -> Option<u64>,
    /// What it loads (1 tiles, 2 a stage's); its slots, how many it uses for tiles, a slot's size and its mesh.
    pub files: u64,
    pub slots: u64,
    pub tile_slots: u64,
    pub slot_size: u64,
    pub slot_mesh: u64,
    /// A mesh's instance in the AI world.
    pub mesh_instance: u64,
}

pub static AT: Given<At> = Given::new();
