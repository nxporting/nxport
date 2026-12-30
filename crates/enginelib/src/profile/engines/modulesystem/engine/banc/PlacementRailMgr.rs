// PlacementRailMgr (Breath of the Wild's name for it; TotK does not name it): the rails of each loaded map file, built from its Rails section. A rail keeps its points'
// places and outgoing handles (Translate, Control1); everything else it reads from the map file's data when asked. A
// rail's points can be moved in place under its slot's write lock, as the game's builder writes them.

use crate::guest::memory::{read_u32, read_u64, write_f32};
use crate::profile::given::{in_main, Given};

/// Where a version keeps it: the static holding it; its slots (one per map file) and their count; a slot's rails, their
/// capacity and its reader / writer lock; a rail's points and their count; a point's size, place and handle; the
/// game's lookup of a rail by hash and the lock's write lock / unlock.
pub struct At {
    pub instance: usize,
    pub slot_count: u64,
    pub slots: u64,
    pub slot_size: u64,
    pub slot_capacity: u64,
    pub slot_rails: u64,
    pub slot_lock: u64,
    pub rail_size: u64,
    pub rail_point_count: u64,
    pub rail_points: u64,
    pub point_size: u64,
    pub point_translate: u64,
    pub point_control1: u64,
    pub find: usize,
    pub lock_write: usize,
    pub unlock_write: usize,
}

pub static AT: Given<At> = Given::new();

/// The game's rail manager.
#[derive(Clone, Copy)]
pub struct PlacementRailMgr(u64);

impl PlacementRailMgr {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        read_u64(in_main(AT.get()?.instance)).filter(|&m| m != 0).map(Self)
    }

    /// The loaded rail `hash`, by the game's own lookup. On the game's thread.
    fn find(&self, hash: u64) -> Option<u64> {
        let a = AT.get()?;
        // SAFETY: the game's lookup, (manager, rail hash) -> rail or null.
        Some(unsafe { crate::guest::call(in_main(a.find) as usize, &[self.0, hash]) }).filter(|&r| r != 0)
    }

    /// Whether the rail `hash` is loaded. On the game's thread.
    pub fn has(&self, hash: u64) -> bool {
        self.find(hash).is_some()
    }

    /// The slot whose rails `rail` is one of: the slots in order up to the manager's count, as the game's lookup walks them.
    fn slot_of(&self, rail: u64) -> Option<u64> {
        let a = AT.get()?;
        let (count, first) = (read_u32(self.0 + a.slot_count)? as u64, read_u64(self.0 + a.slots)?);
        (0..count).map(|i| first + i * a.slot_size).find(|&slot| {
            let (Some(rails), Some(cap)) = (read_u64(slot + a.slot_rails), read_u32(slot + a.slot_capacity)) else { return false };
            rail >= rails && rail < rails + cap as u64 * a.rail_size
        })
    }

    /// Moves the points of the loaded rail `hash` to `points` (place, outgoing handle; one for each of its points): what
    /// its users read next. On the game's thread.
    pub fn set_points(&self, hash: u64, points: &[([f32; 3], Option<[f32; 3]>)]) -> Result<(), String> {
        let a = AT.get().ok_or("not known for this version")?;
        let rail = self.find(hash).ok_or("its map file is not loaded")?;
        let count = read_u32(rail + a.rail_point_count).ok_or("unreadable")? as usize;
        if count != points.len() {
            return Err(format!("it has {count} points loaded, the edit {}: it changes when its map file loads again", points.len()));
        }
        let first = read_u64(rail + a.rail_points).filter(|&p| p != 0).ok_or("it has no points loaded")?;
        let lock = self.slot_of(rail).ok_or("its slot is not found")? + a.slot_lock;
        let write = |at: u64, v: Option<[f32; 3]>| {
            // A point without one has NaN as its first component.
            let v = v.unwrap_or([f32::NAN, 0.0, 0.0]);
            (0..3).for_each(|k| _ = write_f32(at + 4 * k as u64, v[k]));
        };
        // SAFETY: the game's reader / writer lock of the slot, taken for writing as its builder does.
        unsafe { crate::guest::call(in_main(a.lock_write) as usize, &[lock]) };
        for (i, (place, handle)) in points.iter().enumerate() {
            let p = first + i as u64 * a.point_size;
            write(p + a.point_translate, Some(*place));
            write(p + a.point_control1, *handle);
        }
        // SAFETY: as above.
        unsafe { crate::guest::call(in_main(a.unlock_write) as usize, &[lock]) };
        Ok(())
    }
}
