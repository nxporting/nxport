// The registry of the scene's systems (BancLoadMgr, NavMeshMgr, StaticCompoundBodyMgr, WarpMgr, ...), each at a number of its
// own. The name of the registry is ours.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::{in_main, Given};

/// The system at `number`. On the game's main thread; None before the game made it.
pub fn system(number: u64) -> Option<u64> {
    let at = AT.get()?;
    let owner = read_u64(read_u64(in_main(at.owner))?).filter(|&o| o != 0)?;
    // SAFETY: the game's getter (it checks the calling thread), with the live owner.
    let registry = unsafe { crate::guest::call(in_main(at.registry_of) as usize, &[owner]) };
    if registry == 0 || u64::from(read_u32(registry + at.count)?) <= number {
        return None;
    }
    read_u64(read_u64(registry + at.systems)? + 8 * number).filter(|&s| s != 0)
}

/// Where a version keeps it (main + offset).
pub struct At {
    /// The pointer to the static that holds the registry's owner, and the game's getter of the registry from it.
    pub owner: usize,
    pub registry_of: usize,
    /// The systems: how many (u32), and the array of pointers.
    pub count: u64,
    pub systems: u64,
}

pub static AT: Given<At> = Given::new();
