// StaticCompoundBodyMgr: loads a field's static compound files, one for each quarter of a section each way, and makes the
// sets of them (libs::phive).

use super::system_registry;
use crate::guest::memory::{read_cstr, read_u32, read_u64};
use crate::profile::given::Given;
use crate::profile::libs::phive::static_compound::StaticCompoundSet;

/// The game's StaticCompoundBodyMgr.
#[derive(Clone, Copy)]
pub struct StaticCompoundBodyMgr(u64);

impl StaticCompoundBodyMgr {
    /// The game's. On its main thread.
    pub fn instance() -> Option<Self> {
        system_registry::system(AT.get()?.number).map(Self)
    }

    // Members.

    /// The name of the field whose sections it loads ("MainField"), the folder of their files.
    pub fn field(&self) -> Option<String> {
        read_cstr(read_u64(self.0 + AT.get()?.field_name).filter(|&p| p != 0)?, 64)
    }

    /// The path (RomFS, without ".zs") it loaded `set`'s file from: it keeps a record for each section it loads, with the
    /// set made of it and the resource it loaded, which holds the path it was asked for.
    pub fn path_of(&self, set: StaticCompoundSet) -> Option<String> {
        let at = AT.get()?;
        at.record_banks.iter().flat_map(|&bank| (0..at.records_per_bank).map(move |i| self.0 + bank + i * at.record_size)).find_map(|r| {
            (read_u64(r + at.record_set)? == set.0).then_some(())?;
            let resource = read_u64(r + at.record_resource).filter(|&u| u != 0)?;
            read_cstr(read_u64(resource + at.resource_path).filter(|&p| p != 0)?, 256)
        })
    }

    /// Whether each section around its centre is loaded and in the world, or has no file: what it finds at its update. True
    /// where it does not load by a centre.
    pub fn around_loaded(&self) -> bool {
        let Some(at) = AT.get() else { return true };
        let by_centre = read_u32(self.0 + at.load_kind) == Some(1);
        !by_centre || read_u32(self.0 + at.around_loaded).is_none_or(|v| v as u8 != 0)
    }
}

/// The name of the field the game is in. On its main thread.
pub fn field() -> Option<String> {
    StaticCompoundBodyMgr::instance()?.field()
}

/// The files of the sections of `field` that have ground in the rectangle (x0, z0, x1, z1), as the loader names them: by the
/// section's letter along x and its number along z, and the quarter of it in each direction.
pub fn section_files(field: &str, area: [f32; 4]) -> Vec<String> {
    let Some(at) = AT.get() else { return Vec::new() };
    let [columns, rows] = at.field_sections.map(|n| n * 4);
    let quarter = at.section_size / 4.0;
    let across = |k: usize, count: u32| {
        let of = |v: f32| ((v - at.field_corner[k]) / quarter).floor();
        (of(area[k]).max(0.0) as u32)..((of(area[k + 2]) + 1.0).clamp(0.0, count as f32) as u32)
    };
    across(0, columns)
        .flat_map(|x| across(1, rows).map(move |z| (x, z)))
        .map(|(x, z)| {
            let (letter, number) = ((b'A' + (x / 4) as u8) as char, z / 4 + 1);
            format!("Phive/StaticCompoundBody/{field}/{field}_{letter}-{number}_X{}_Z{}.Nin_NX_NVN.bphsc.zs", x % 4, z % 4)
        })
        .collect()
}

/// Where a version keeps it and its members.
pub struct At {
    /// Its number in the system registry.
    pub number: u64,
    /// The fields' sections: the corner of the first (x, z), how many there are along x and z, and a section's side.
    pub field_corner: [f32; 2],
    pub field_sections: [u32; 2],
    pub section_size: f32,
    pub field_name: u64,
    /// How it loads them (1: those around its centre), and whether all of those are there (a byte).
    pub load_kind: u64,
    pub around_loaded: u64,
    /// Its records of the sections it loads: where each bank starts (in it), how many records one has and the size of a
    /// record; in one, the set, and the resource's loading state (a handle), where its resource keeps the path it was loaded
    /// from (a char*).
    pub record_banks: &'static [u64],
    pub records_per_bank: u64,
    pub record_size: u64,
    pub record_set: u64,
    pub record_resource: u64,
    pub resource_path: u64,
}

pub static AT: Given<At> = Given::new();
