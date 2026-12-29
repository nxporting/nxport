// The game's warp to a place, as its map screen asks for one: the player goes there behind a loading screen, and the
// world around it is loaded anew.

use crate::guest::memory::read_u64;
use crate::profile::given::{in_main, Given};

/// Where a version keeps it (main + offset).
pub struct At {
    /// The pointer to the static that holds the system registry's owner, and its getter: (owner, entry) -> system.
    pub systems: usize,
    pub system_of: usize,
    /// The warp system's entry.
    pub entry: u64,
    /// (system, const Vector3f* position, const Vector3f* rotation)
    pub warp: usize,
}

pub static AT: Given<At> = Given::new();

/// Warps the player to `place`. On the game's main thread; false where the game has no such system (yet).
pub fn to(place: [f32; 3]) -> bool {
    let Some(a) = AT.get() else { return false };
    let Some(owner) = read_u64(in_main(a.systems)).and_then(read_u64).filter(|&o| o != 0) else { return false };
    let rotation = [0.0f32; 3];
    // SAFETY: the game's getter and request, with its live registry; both copy the vectors.
    unsafe {
        let system = crate::guest::call(in_main(a.system_of) as usize, &[owner, a.entry]);
        if system == 0 {
            return false;
        }
        crate::guest::call(in_main(a.warp) as usize, &[system, place.as_ptr() as u64, rotation.as_ptr() as u64]);
    }
    true
}
