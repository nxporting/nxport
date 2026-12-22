// Static compound sets: the collision of a loaded .bphsc file (one per map section), whose entries are map entries'
// collision as instances in Havok compound shapes. A map entry names its own by a handle (set id, entry). The binary does
// not name this class.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::Given;
use crate::profile::libs::hknp_compound_shape::HknpCompoundShape;

/// A handle with no entry.
const NONE: u64 = u64::MAX;

/// A static compound set.
#[derive(Clone, Copy, PartialEq)]
pub struct StaticCompoundSet(pub u64);

impl StaticCompoundSet {
    /// The set a map entry's handle names, and the entry's index in it.
    pub fn of(handle: u64) -> Option<(Self, u64)> {
        (handle != NONE).then_some(())?;
        Some((Self::by_id(handle as u32)?, handle >> 48))
    }

    /// The set with id `id`.
    fn by_id(id: u32) -> Option<Self> {
        let at = AT.get()?;
        let mgr = read_u64(crate::profile::given::in_main(at.instance as usize)).and_then(read_u64)?;
        let sets = read_u64(mgr + at.sets_owner)?;
        // A sead::OffsetList: its head, and where each set's link is.
        let head = sets + at.sets;
        let offset = u64::from(read_u32(sets + at.sets_offset)?);
        let mut node = read_u64(head + 8)?;
        for _ in 0..4096 {
            if node == 0 || node == head {
                return None;
            }
            let set = node.wrapping_sub(offset);
            if read_u32(set + at.set_id)? == id {
                return Some(Self(set));
            }
            node = read_u64(node + 8)?;
        }
        None
    }

    // Members.

    /// Its file's data.
    fn info(&self) -> Option<u64> {
        read_u64(self.0 + AT.get()?.set_info)
    }

    /// Its loaded file, where it is in memory and its size: the game loads it in place, so an instance record of it is at
    /// its file offset from there. None unless it starts as the file does ("Phive").
    pub fn loaded_file(&self) -> Option<(u64, usize)> {
        let at = AT.get()?;
        let info = self.info()?;
        let (base, size) = (read_u64(info + at.file_base)?, read_u32(info + at.file_size)?);
        (read_u32(base)? == u32::from_le_bytes(*b"Phiv") && size > 0).then_some((base, size as usize))
    }

    // Added methods.

    /// The compound shapes and Havok instance ids of entry `entry`, as the game finds them when it switches the entry's
    /// collision on or off.
    pub fn entry_instances(&self, entry: u64) -> Vec<(HknpCompoundShape, u16)> {
        let mut out = Vec::new();
        let (Some(at), Some(info)) = (AT.get(), self.info()) else { return out };
        let set = self.0;
        let (Some(entries), Some(table)) = (read_u32(info + at.entry_count), read_u64(info + at.entries)) else { return out };
        if entry >= u64::from(entries) {
            return out;
        }
        let e = table + entry * at.entry_size;
        let (Some(first), Some(last), Some(layer)) = (read_u32(e), read_u32(e + 4), read_u32(e + at.entry_layer)) else {
            return out;
        };
        let layer = u64::from(layer & 0xffff);
        let (Some(count), Some(records)) = (read_u32(info + at.instance_count), read_u64(info + at.instances)) else {
            return out;
        };
        let base = crate::guest::loader::main_base() as u64;
        let Some(key) = read_u64(base + at.component_key).filter(|&k| read_u64(k).is_some_and(|v| v != 0)) else {
            return out;
        };
        for i in first..=last.min(count.saturating_sub(1)) {
            // SAFETY: the game's function, with a live set.
            let body = unsafe { crate::guest::call((base + at.body_of) as usize, &[set, layer, u64::from(i)]) };
            let Some(holder) = (body != 0).then(|| read_u64(body + at.body_holder)).flatten().filter(|&h| h != 0) else { continue };
            let Some(get) = read_u64(holder).and_then(read_u64) else { continue };
            // SAFETY: the holder's own virtual, as the game calls it.
            let part = unsafe { crate::guest::call(get as usize, &[holder, key]) };
            let Some(shape) = (part != 0).then(|| read_u64(part + at.part_shape)).flatten().filter(|&s| s != 0) else { continue };
            let Some(id) = read_u32(records + u64::from(i) * at.instance_size + at.instance_id).map(|v| v as u16) else { continue };
            out.push((HknpCompoundShape(shape), id));
        }
        out
    }
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The owner of the sets (a global pointer to it), where it keeps the object holding them, the list in that, and
    /// where each set's link is.
    pub instance: u64,
    pub sets_owner: u64,
    pub sets: u64,
    pub sets_offset: u64,
    /// A set's id and its file's data; in that, where the loaded file is and its size.
    pub set_id: u64,
    pub set_info: u64,
    pub file_base: u64,
    pub file_size: u64,
    /// The file's entries (count, array, size, the u16 that picks the bodies) and instance records (count, array, size,
    /// the Havok instance id in one).
    pub entry_count: u64,
    pub entries: u64,
    pub entry_size: u64,
    pub entry_layer: u64,
    pub instance_count: u64,
    pub instances: u64,
    pub instance_size: u64,
    pub instance_id: u64,
    /// The body of an instance (set, u16, instance); the body's part holder, the key its virtual 0 takes (a global), and
    /// the part's compound shape.
    pub body_of: u64,
    pub body_holder: u64,
    pub component_key: u64,
    pub part_shape: u64,
}

pub static AT: Given<At> = Given::new();
