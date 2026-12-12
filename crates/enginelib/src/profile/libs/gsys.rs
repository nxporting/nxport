// Nintendo's gsys scene library, as far as the editor reads it: a model scene's environment (gsys::ModelSceneEnv) and
// the env sets it can switch between, each a named combination of environment parameter files.

use crate::guest::memory::{read_cstr, read_u32, read_u64};

/// Where a version of the library keeps what this reads (offsets, bits), given by the game's profile.
pub struct Layout {
    /// gsys::ModelScene embeds its ModelSceneEnv here.
    pub scene_env: u64,
    /// ModelSceneEnv: its data set units (count, array).
    pub env_unit_count: u64,
    pub env_units: u64,
    /// A unit's env sets (count, array of set_size-byte entries, each named by a string pointer at set_name).
    pub unit_set_count: u64,
    pub unit_sets: u64,
    pub set_size: u64,
    pub set_name: u64,
    /// A unit's active env set (written by the switch).
    pub unit_active_set: u64,
}

static LAYOUT: std::sync::OnceLock<Layout> = std::sync::OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

fn l() -> &'static Layout {
    LAYOUT.get().expect("gsys: no layout given")
}

/// Where gsys::ModelScene embeds its ModelSceneEnv.
pub fn scene_env() -> u64 {
    l().scene_env
}

/// The first data set unit of a scene's environment.
fn unit0(scene: u64) -> Option<u64> {
    let env = scene + l().scene_env;
    let units = read_u64(env + l().env_units)?;
    (read_u32(env + l().env_unit_count)? != 0 && units != 0).then_some(units)
}

/// The env set a scene's environment is switched to.
pub fn active_env_set(scene: u64) -> Option<u32> {
    read_u32(unit0(scene)? + l().unit_active_set)
}

/// The names of the env sets of a scene's first data set unit, by index (empty slots skipped, indices kept).
pub fn env_sets(scene: u64) -> Vec<(u32, String)> {
    let Some(unit) = unit0(scene) else {
        return Vec::new();
    };
    let (Some(count), Some(sets)) = (read_u32(unit + l().unit_set_count), read_u64(unit + l().unit_sets)) else {
        return Vec::new();
    };
    (0..count.min(256))
        .filter_map(|i| {
            let set = sets + i as u64 * l().set_size;
            let name = read_u64(set + l().set_name).and_then(|p| read_cstr(p, 128))?;
            Some((i, name))
        })
        .collect()
}
