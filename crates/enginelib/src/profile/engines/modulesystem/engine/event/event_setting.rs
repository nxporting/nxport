// engine::event::EventSettingParam: what the game parsed of an event's setting file (Event/EventSetting/<name>
// .engine__event__EventSettingParam.gyml). The event table keeps one record per event in a tree keyed by the name's hash;
// the game finds an event's setting by that lookup (its request path, EventMgr::request), and so does this.

use crate::guest::memory::{read_cstr, read_u32, read_u64, read_u8};
use crate::profile::given::{in_main, Given};

/// An event's setting: the fields the Event flow window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    pub name: String,
    /// The flowchart file's source name ("Work/Event/EventFlow/<file>.evfc") and its entry point.
    pub flowchart: String,
    pub entry_point: String,
    /// "Timeline" or "Movie"; none for a flowchart.
    pub file_type: String,
    pub timeline: String,
    pub movie: String,
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The static holding the event table.
    pub table: usize,
    /// The table's tree root, and a tree node's children, record and valid flag.
    pub root: u64,
    pub left: u64,
    pub right: u64,
    pub record: u64,
    pub valid: u64,
    /// The game's lookup (table, &name) -> record or null.
    pub find: usize,
    /// The record's vtable slot that gives its EventSettingParam.
    pub param_slot: u64,
    /// The EventSettingParam's string fields, and its file type (an enum index; names from the game's table, see below).
    pub name: u64,
    pub entry_point: u64,
    pub flowchart: u64,
    pub movie: u64,
    pub timeline: u64,
    pub file_type: u64,
    /// The enum's names table (main + offset), where its names start (8 bytes each), and the type that is a flowchart.
    pub type_names: usize,
    pub type_names_at: u64,
    pub flowchart_type: u32,
}

pub static AT: Given<At> = Given::new();

fn text(p: Option<u64>) -> String {
    p.filter(|&p| p != 0).and_then(|p| read_cstr(p, 256)).unwrap_or_default()
}

fn setting(at: &At, record: u64) -> Option<Setting> {
    let slot = read_u64(read_u64(record)? + at.param_slot)?;
    // SAFETY: the record's own accessor, on the game's thread.
    let p = unsafe { crate::guest::call(slot as usize, &[record]) };
    if p == 0 {
        return None;
    }
    let kind = read_u32(p + at.file_type)?;
    let file_type = if kind == at.flowchart_type {
        String::new()
    } else {
        text(read_u64(in_main(at.type_names) + at.type_names_at + u64::from(kind) * 8))
    };
    let field = |o| text(read_u64(p + o));
    Some(Setting {
        name: field(at.name),
        flowchart: field(at.flowchart),
        entry_point: field(at.entry_point),
        file_type,
        timeline: field(at.timeline),
        movie: field(at.movie),
    })
}

fn table(at: &At) -> Option<u64> {
    read_u64(in_main(at.table)).filter(|&t| t != 0)
}

/// The setting of event `name`, by the game's lookup. On the game's thread.
pub fn find(name: &str) -> Option<Setting> {
    let at = AT.get()?;
    let top = std::ffi::CString::new(name).ok()?;
    let top_ptr = top.as_ptr() as u64;
    // SAFETY: the game's lookup, which hashes the string and walks the table's tree.
    let record = unsafe { crate::guest::call(in_main(at.find) as usize, &[table(at)?, &top_ptr as *const u64 as u64]) };
    setting(at, record).filter(|_| record != 0)
}

/// Every event's setting the table holds, in name order. On the game's thread.
pub fn all() -> Vec<Setting> {
    let Some(at) = AT.get() else { return Vec::new() };
    let Some(table) = table(at) else { return Vec::new() };
    let mut found = Vec::new();
    let mut nodes = vec![read_u64(table + at.root).unwrap_or(0)];
    while let Some(node) = nodes.pop() {
        if node == 0 {
            continue;
        }
        nodes.extend([read_u64(node + at.left).unwrap_or(0), read_u64(node + at.right).unwrap_or(0)]);
        if read_u8(node + at.valid).is_some_and(|v| v != 0) {
            found.extend(read_u64(node + at.record).filter(|&r| r != 0).and_then(|r| setting(at, r)));
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}
