// ReferencePositions: the places the game loads the world around. ModuleSystem keeps a few: the first is the player's,
// and past the first two are extra ones, which its cutscenes set to load what they show next. The actor system gives
// them. The binary does not name this class.

use crate::guest::memory::{read_u64, readable_exec};
use crate::profile::given::{in_main, Given};

/// The game's ReferencePositions.
#[derive(Clone, Copy)]
pub struct ReferencePositions(u64);

impl ReferencePositions {
    /// The actor system's, from the static it keeps that in.
    pub fn instance() -> Option<Self> {
        let at = AT.get()?;
        let system = read_u64(in_main(at.owner)).and_then(read_u64).and_then(read_u64).filter(|&x| x != 0)?;
        // SAFETY: the actor system's own method.
        unsafe { call(system, at.method_reference_positions, &[]) }.filter(|&p| p != 0).map(Self)
    }

    // Methods.

    /// The position at `index`, if it has one.
    pub fn try_get(&self, index: u64) -> Option<[f32; 3]> {
        let mut out = [0.0f32; 3];
        // SAFETY: its own method, on the thread that runs it.
        let got = unsafe { call(self.0, AT.get()?.method_try_get, &[out.as_mut_ptr() as u64, index]) }?;
        (got & 1 != 0).then_some(out)
    }

    pub fn set(&self, place: [f32; 3], index: u64) {
        let Some(at) = AT.get() else { return };
        // SAFETY: as in try_get.
        unsafe { call(self.0, at.method_set, &[place.as_ptr() as u64, index]) };
    }

    /// Sets the extra position `index` (past the first two).
    pub fn set_extra(&self, place: [f32; 3], index: u64) {
        let Some(at) = AT.get() else { return };
        // SAFETY: as in try_get.
        unsafe { call(self.0, at.method_set_extra, &[place.as_ptr() as u64, index]) };
    }

    pub fn clear_extra(&self, index: u64) {
        let Some(at) = AT.get() else { return };
        // SAFETY: as in try_get.
        unsafe { call(self.0, at.method_clear_extra, &[index]) };
    }
}

/// Calls `object`'s method at vtable offset `method`.
unsafe fn call(object: u64, method: u64, args: &[u64]) -> Option<u64> {
    let f = read_u64(read_u64(object)? + method).filter(|&f| readable_exec(f as usize))?;
    let mut all = vec![object];
    all.extend(args);
    Some(crate::guest::call(f as usize, &all))
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Points at the static pointer to the actor system, which gives them.
    pub owner: usize,
    /// Its methods (vtable offsets), and the actor system's that gives it.
    pub method_reference_positions: u64,
    pub method_set: u64,
    pub method_try_get: u64,
    pub method_set_extra: u64,
    pub method_clear_extra: u64,
}

pub static AT: Given<At> = Given::new();
