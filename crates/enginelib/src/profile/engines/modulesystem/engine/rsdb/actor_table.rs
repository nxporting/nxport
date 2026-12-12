// engine::rsdb::ActorTable: the engine's table of actor types (RSDB/ActorInfo), one row per type with what the build
// resolved from its parameters ($parent chain and all): its category, radii and model.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::editor::formats::byml::{self, Byml};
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
    let Ok(rows) = byml::parse(table.data()) else { return HashMap::new() };
    let text = |row: &Byml, key: &str| row.get(key).and_then(Byml::as_str).map(str::to_string);
    rows.as_array()
        .unwrap_or_default()
        .iter()
        .filter_map(|row| Some((text(row, "__RowId")?, text(row, "Category")?)))
        .collect()
}
