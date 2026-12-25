// The game's GameDataMgr: every value the game keeps by name (GameDataList), typed tables looked up by the hash of the
// name. Values set are queued and take effect at the manager's next update; any thread may set them.

use std::ffi::CStr;

use crate::guest::memory::read_u64;
use crate::profile::given::{in_main, Given};

/// Where a version keeps it (main + offset).
pub struct At {
    /// The static holding the manager.
    pub instance: usize,
    /// The hash of a name: (name, seed 0).
    pub hash: usize,
    /// Sets a Bool: (manager, value, hash); gets one: (manager, &out, hash) -> whether it exists.
    pub set_bool: usize,
    pub get_bool: usize,
}

pub static AT: Given<At> = Given::new();

fn manager() -> Option<(u64, &'static At)> {
    let a = AT.get()?;
    Some((read_u64(in_main(a.instance)).filter(|&m| m != 0)?, a))
}

fn hash(a: &At, name: &CStr) -> u32 {
    // SAFETY: the game's hash function, of a C string.
    unsafe { crate::guest::call(in_main(a.hash) as usize, &[name.as_ptr() as u64, 0]) as u32 }
}

/// The Bool `name`, if the game has it.
pub fn bool(name: &CStr) -> Option<bool> {
    let (mgr, a) = manager()?;
    let mut out = 0u8;
    // SAFETY: the game's getter, writing one byte.
    let found = unsafe { crate::guest::call(in_main(a.get_bool) as usize, &[mgr, &raw mut out as u64, hash(a, name) as u64]) } & 1 != 0;
    found.then_some(out & 1 != 0)
}

/// Sets the Bool `name` (from the manager's next update). Whether the manager is there.
pub fn set_bool(name: &CStr, value: bool) -> bool {
    let Some((mgr, a)) = manager() else { return false };
    // SAFETY: the game's setter, which queues the value.
    unsafe { crate::guest::call(in_main(a.set_bool) as usize, &[mgr, value as u64, hash(a, name) as u64]) };
    true
}

/// The developers' reset of what is around the player to as placed: the Main sequence's selector picks ResetGimmick when it
/// sees the request, and Main.module runs ResetGimmickImpl, then clears it (moved and taken objects back, live actors made again; what is gone for good,
/// such as killed enemies, stays gone, as with the developers' reset).
pub fn reset_gimmick() -> bool {
    bool(c"DebugParam.IsRequestedResetGimmick").is_some() && set_bool(c"DebugParam.IsRequestedResetGimmick", true)
}
