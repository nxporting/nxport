// game::scene::BancLoadMgr: loads the map files of the areas around the player, by a grid over the field.

use super::system_registry;
use crate::profile::given::Given;

/// The game's BancLoadMgr.
#[derive(Clone, Copy)]
pub struct BancLoadMgr(u64);

impl BancLoadMgr {
    /// The game's. On its main thread.
    pub fn instance() -> Option<Self> {
        system_registry::system(AT.get()?.number).map(Self)
    }

    // Added methods.

    /// The map grid's area containing `position`, named as the game names it ("H-4": column from 'A', row from '1'), from
    /// its grid: origin x / z, cell size x / z, cell count x / z (i32 each), as it maps places
    /// to the areas it loads (TotK 1.1.2 main+0xab32b8 does it inline while it loads, unloads or queries the areas around a
    /// place, at half-cell resolution, so there is no function of the game's that returns the name).
    pub fn area_at(&self, position: [f32; 3]) -> Option<String> {
        let grid = self.0 + AT.get()?.grid;
        let at = |i: u64| crate::guest::memory::read_u32(grid + 4 * i).map(|v| v as i32);
        let (ox, oz, sx, sz, nx, nz) = (at(0)?, at(1)?, at(2)?, at(3)?, at(4)?, at(5)?);
        if sx <= 0 || sz <= 0 {
            return None;
        }
        let cx = ((position[0] - ox as f32) / sx as f32).floor() as i32;
        let cz = ((position[2] - oz as f32) / sz as f32).floor() as i32;
        ((0..nx).contains(&cx) && (0..nz).contains(&cz)).then(|| format!("{}-{}", (b'A' + cx as u8) as char, (b'1' + cz as u8) as char))
    }
}

/// Where a version keeps it and its members.
pub struct At {
    /// Its number in the system registry.
    pub number: u64,
    /// The map grid: origin x / z, cell size x / z, cell count x / z (i32 each).
    pub grid: u64,
}

pub static AT: Given<At> = Given::new();
