// engine::rsdb::ActorTable: the engine's table of actor types (RSDB/ActorInfo), one row per type with what the build
// resolved from its parameters ($parent chain and all): its category, radii and model.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::profile::libs::byaml::ByamlIter;
use crate::profile::engines::modulesystem::ares::Handle;

/// The category of actor type `name`. Loads the table the first time: on the game's main thread.
pub fn category(name: &str) -> Option<&'static str> {
    static CATEGORIES: OnceLock<HashMap<String, String>> = OnceLock::new();
    CATEGORIES.get_or_init(categories).get(name).map(String::as_str)
}

fn categories() -> HashMap<String, String> {
    let Some(table) = AT.get().and_then(|at| Handle::load(at.path)) else { return HashMap::new() };
    let Ok(rows) = ByamlIter::new(table.data()) else { return HashMap::new() };
    let row = |i| -> Option<(String, String)> {
        let row = rows.try_get_iter_by_index(i).ok()??;
        let text = |key| row.try_get_string_by_key(key).ok().flatten().map(str::to_string);
        Some((text("__RowId")?, text("Category")?))
    };
    (0..rows.get_size().unwrap_or(0)).filter_map(row).collect()
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The table's path (it names the version).
    pub path: &'static str,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
