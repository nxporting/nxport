// engine::rsdb::ActorTable: the engine's table of actor types (RSDB/ActorInfo), one row per type with what the build
// resolved from its parameters ($parent chain and all): its category, radii and model.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::profile::libs::byaml::ByamlIter;
use crate::profile::engines::modulesystem::ares::Handle;

/// Where a version keeps it, given by the game's profile: the table's path (it names the version).
pub struct Layout {
    pub path: &'static str,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();

pub fn set_layout(layout: Layout) {
    let _ = LAYOUT.set(layout);
}

/// The category of actor type `name`. Loads the table the first time: on the game's main thread.
pub fn category(name: &str) -> Option<&'static str> {
    static CATEGORIES: OnceLock<HashMap<String, String>> = OnceLock::new();
    CATEGORIES.get_or_init(categories).get(name).map(String::as_str)
}

fn categories() -> HashMap<String, String> {
    let Some(table) = LAYOUT.get().and_then(|l| Handle::load(l.path)) else { return HashMap::new() };
    let Ok(rows) = ByamlIter::new(table.data()) else { return HashMap::new() };
    let row = |i| -> Option<(String, String)> {
        let row = rows.try_get_iter_by_index(i).ok()??;
        let text = |key| row.try_get_string_by_key(key).ok().flatten().map(str::to_string);
        Some((text("__RowId")?, text("Category")?))
    };
    (0..rows.get_size().unwrap_or(0)).filter_map(row).collect()
}
