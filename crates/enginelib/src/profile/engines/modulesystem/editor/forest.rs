// Forest: the game's placement of trees, plants and the like many at a time. Each placed one is a record (its
// PreActor's hash, where it stands) in a manager's sections; the manager's cells (one per level of detail) draw them as
// copies of a model, and placing one writes back into its record which model of the cell and which copy of it are
// its, per level. The copies themselves keep no PreActor: the record is what names it.

use crate::guest::memory::{read_u32, read_u64};

/// A record and the copy it is drawn as, for each placed one with a copy: (record, instance).
fn placed(mut each: impl FnMut(u64, u64) -> bool) {
    let Some(a) = AT.get() else { return };
    let some = |x: u64| read_u64(x).filter(|&v| v != 0);
    let count = |x: u64, max: u32| read_u32(x).unwrap_or(0).min(max) as u64;
    let Some(forest) = some(crate::guest::loader::main_base() as u64 + a.forest) else { return };
    let Some(managers) = some(forest + a.managers + 8) else { return };
    for m in 0..count(forest + a.managers, 16) {
        let Some(manager) = some(managers + 8 * m) else { continue };
        let cells: Vec<(u64, u64)> = match some(manager + a.cells + 8) {
            Some(list) => (0..count(manager + a.cells, 16))
                .filter_map(|c| some(list + 8 * c))
                .filter_map(|cell| Some((cell, read_u32(cell + a.cell_level)? as u64)))
                .collect(),
            None => continue,
        };
        let Some(sections) = some(manager + a.sections + 8) else { continue };
        for s in 0..count(manager + a.sections, 64) {
            let section = sections + 16 * s;
            let Some(records) = some(section + 8) else { continue };
            for r in 0..count(section, 1 << 20) {
                let record = records + a.record_size * r;
                for &(cell, level) in &cells {
                    let model = read_u32(record + a.record_model + 2 * level).map_or(0xffff, |v| v as u16 as u64);
                    let copy = read_u32(record + a.record_copy + 2 * level).map_or(0xffff, |v| v as u16 as u64);
                    if model == 0xffff || copy == 0xffff || model >= count(cell + a.cell_models, 1 << 16) {
                        continue;
                    }
                    let Some(instance) = some(cell + a.cell_models + 8)
                        .and_then(|e| some(e + a.model_entry_size * model + a.entry_copies))
                        .and_then(|list| some(list + 8 * copy))
                    else {
                        continue;
                    };
                    if !each(record, instance) {
                        return;
                    }
                }
            }
        }
    }
}

/// The hash of the placed one a Forest copy is drawn for, if it is one.
pub fn owner(instance: u64) -> Option<u64> {
    let mut hash = None;
    placed(|record, i| {
        if i == instance {
            hash = read_u64(record);
        }
        hash.is_none()
    });
    hash
}

/// The copies a placed PreActor is drawn as, if the Forest places it.
pub fn copies(hash: u64) -> Vec<u64> {
    let mut out = Vec::new();
    placed(|record, i| {
        if read_u64(record) == Some(hash) {
            out.push(i);
        }
        true
    });
    out
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The Forest (main + offset); its managers (a count, their addresses 8 bytes on).
    pub forest: u64,
    pub managers: u64,
    /// A manager's cells and sections (each a count, then the address 8 bytes on); a section is a count and the
    /// address of its records 8 bytes on.
    pub cells: u64,
    pub sections: u64,
    /// A record's size; where in it the model and the copy it is drawn as are kept, two bytes for each level.
    pub record_size: u64,
    pub record_model: u64,
    pub record_copy: u64,
    /// A cell's level of detail; its models (a count, then their entries 8 bytes on); an entry's size and its copies.
    pub cell_level: u64,
    pub cell_models: u64,
    pub model_entry_size: u64,
    pub entry_copies: u64,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
