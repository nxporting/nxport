// The game's warp to a place, as its map screen asks for one: the player goes there behind a loading screen, and the
// world around it is loaded anew.

use super::system_registry;
use crate::profile::given::{in_main, Given};

/// Where a version keeps it (main + offset).
pub struct At {
    /// The warp system's number in the system registry.
    pub number: u64,
    /// (system, const Vector3f* position, const Vector3f* rotation)
    pub warp: usize,
}

pub static AT: Given<At> = Given::new();

/// Warps the player to `place`. On the game's main thread; false where the game has no such system (yet).
pub fn to(place: [f32; 3]) -> bool {
    let Some(a) = AT.get() else { return false };
    let Some(system) = system_registry::system(a.number) else { return false };
    let rotation = [0.0f32; 3];
    // SAFETY: the game's request, with its live system; it copies the vectors.
    unsafe { crate::guest::call(in_main(a.warp) as usize, &[system, place.as_ptr() as u64, rotation.as_ptr() as u64]) };
    true
}
