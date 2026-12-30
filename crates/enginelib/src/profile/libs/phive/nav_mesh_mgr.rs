// NavMeshMgr: loads the nav mesh files of the field or stage into the AI world, for a field the tiles around its centre.
// What else the world holds, objects made for themselves (DynamicNavMesh).

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::{in_main, Given};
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
    /// The game's: an entry of the system registry. On the game's thread.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        let owner = read_u64(read_u64(in_main(at.systems as usize))?)?;
        // SAFETY: the game's getter, with its live registry owner.
        let registry = unsafe { crate::guest::call(in_main(at.registry_of as usize) as usize, &[owner]) };
        if registry == 0 || u64::from(read_u32(registry + at.registry_count)?) <= at.entry {
            return None;
        }
        read_u64(read_u64(registry + at.registry_entries)? + 8 * at.entry).filter(|&m| m != 0).map(Self)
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
    /// The global (a pointer to a pointer) of the system registry's owner, the game's getter of the registry from it, the
    /// registry's entries (count, array) and which one the manager is.
    pub systems: u64,
    pub registry_of: u64,
    pub registry_count: u64,
    pub registry_entries: u64,
    pub entry: u64,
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
