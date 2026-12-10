// The places the game loads the world around. ModuleSystem keeps a few: the first is the player's, and past the first two
// are extra ones, which its cutscenes set to load what they show next.

use crate::editor::{read_u64, readable_exec};

/// The methods (vtable offsets) of the object that gives them, and theirs.
const METHOD_REFERENCE_POSITIONS: u64 = 0x90;
const METHOD_SET_EXTRA: u64 = 0x48;
const METHOD_CLEAR_EXTRA: u64 = 0x50;
/// The extra one the editor's camera takes: the last, as the game fills them from the first.
const EXTRA: u64 = 3;

unsafe fn call(object: u64, method: u64, args: &[u64]) -> Option<u64> {
    let f = read_u64(read_u64(object)? + method).filter(|&f| readable_exec(f as usize))?;
    let mut all = vec![object];
    all.extend(args);
    Some(crate::guest::call(f as usize, &all))
}

/// Has the game load the world around `place` too, or no more. `owner` points at the static pointer to the actor system. On
/// the game's main thread.
pub fn set_extra(owner: u64, place: Option<[f32; 3]>) {
    let Some(x) = read_u64(owner).and_then(read_u64).and_then(read_u64).filter(|&x| x != 0) else { return };
    // SAFETY: live objects' own methods, on the thread that runs them.
    unsafe {
        let Some(positions) = call(x, METHOD_REFERENCE_POSITIONS, &[]).filter(|&p| p != 0) else { return };
        match place {
            Some(place) => call(positions, METHOD_SET_EXTRA, &[place.as_ptr() as u64, EXTRA]),
            None => call(positions, METHOD_CLEAR_EXTRA, &[EXTRA]),
        };
    }
}
