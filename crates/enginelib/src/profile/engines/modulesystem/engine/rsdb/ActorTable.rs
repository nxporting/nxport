// engine::rsdb::ActorTable: the engine's table of actor types (RSDB/ActorInfo), one row per type with what the build
// resolved from its parameters ($parent chain and all): its category, radii and model. Read from the file, which the
// game loads for us and whose keys are the same in every version; the rows the game parses from it are laid out per version.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::profile::libs::byaml::iter::ByamlIter;
use crate::profile::engines::modulesystem::ares::Handle;

/// A type's row: its category, and whether it has a model (its model box is not the empty box the build writes for
/// types without one: min +FLT_MAX).
struct Row {
    category: Option<String>,
    has_model: Option<bool>,
}

/// The category of actor type `name`. Loads the table the first time: on the game's main thread.
pub fn category(name: &str) -> Option<&'static str> {
    rows().get(name)?.category.as_deref()
}

/// Whether actor type `name` has a model; None if the table does not say. Loads the table the first time: on the game's
/// main thread.
pub fn has_model(name: &str) -> Option<bool> {
    rows().get(name)?.has_model
}

/// The names of all actor types, in order. Loads the table the first time: on the game's main thread.
pub fn names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = rows().keys().map(String::as_str).collect();
    names.sort_unstable();
    names
}

fn rows() -> &'static HashMap<String, Row> {
    static ROWS: OnceLock<HashMap<String, Row>> = OnceLock::new();
    ROWS.get_or_init(read)
}

/// BYML's float node type.
const FLOAT: u8 = 0xd2;

fn read() -> HashMap<String, Row> {
    let Some(table) = AT.get().and_then(|at| Handle::load(at.path)) else { return HashMap::new() };
    let Ok(rows) = ByamlIter::new(table.data()) else { return HashMap::new() };
    let row = |i| -> Option<(String, Row)> {
        let row = rows.try_get_iter_by_index(i).ok()??;
        let text = |key| row.try_get_string_by_key(key).ok().flatten().map(str::to_string);
        // The box's minimum, a vector as a dictionary (X, Y, Z) or an array.
        let min_x = row.try_get_iter_by_key("ModelAabbMin").ok().flatten().and_then(|v| {
            let d = match v.get_byaml_data_by_key("X").ok().flatten() {
                Some(d) => d,
                None => v.get_byaml_data_by_index(0).ok()?,
            };
            (d.get_type() == FLOAT).then(|| f32::from_bits(d.get_value()))
        });
        Some((text("__RowId")?, Row { category: text("Category"), has_model: min_x.map(|x| x != f32::MAX) }))
    };
    (0..rows.get_size().unwrap_or(0)).filter_map(row).collect()
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The table's path (it names the version).
    pub path: &'static str,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
