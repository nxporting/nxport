// Nintendo's gsys scene library, as far as the editor reads it: a model scene's environment (gsys::ModelSceneEnv) and
// the env sets it can switch between, each a named combination of environment parameter files.

use crate::editor::{read_cstr, read_u32, read_u64};

/// gsys::ModelScene embeds its ModelSceneEnv here.
pub const SCENE_ENV: u64 = 0x238;
/// ModelSceneEnv: its data set units (count, array).
const ENV_UNIT_COUNT: u64 = 0x608;
const ENV_UNITS: u64 = 0x610;
/// A unit's env sets (count, array of SET_SIZE-byte entries, each named by a string pointer at SET_NAME).
const UNIT_SET_COUNT: u64 = 0x4c0;
const UNIT_SETS: u64 = 0x4c8;
const SET_SIZE: u64 = 0x228;
const SET_NAME: u64 = 0x8;
/// A unit's active env set (written by the switch).
const UNIT_ACTIVE_SET: u64 = 0x518;

/// The first data set unit of a scene's environment.
fn unit0(scene: u64) -> Option<u64> {
    let env = scene + SCENE_ENV;
    let units = read_u64(env + ENV_UNITS)?;
    (read_u32(env + ENV_UNIT_COUNT)? != 0 && units != 0).then_some(units)
}

/// The env set a scene's environment is switched to.
pub fn active_env_set(scene: u64) -> Option<u32> {
    read_u32(unit0(scene)? + UNIT_ACTIVE_SET)
}

/// The names of the env sets of a scene's first data set unit, by index (empty slots skipped, indices kept).
pub fn env_sets(scene: u64) -> Vec<(u32, String)> {
    let Some(unit) = unit0(scene) else {
        return Vec::new();
    };
    let (Some(count), Some(sets)) = (read_u32(unit + UNIT_SET_COUNT), read_u64(unit + UNIT_SETS)) else {
        return Vec::new();
    };
    (0..count.min(256))
        .filter_map(|i| {
            let set = sets + i as u64 * SET_SIZE;
            let name = read_u64(set + SET_NAME).and_then(|p| read_cstr(p, 128))?;
            Some((i, name))
        })
        .collect()
}
