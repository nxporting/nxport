// The game's scene manager (SplSceneMgr): a scene change by name, as the game's sequences ask for one. Loading a versus
// stage alone is the Plaza's solo walk-through (Recon): the versus settings say walk-through, Turf War and an hour, then
// the stage's scene is asked for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use crate::guest::memory::{read_u32, read_u64, write_u32};
use crate::profile::engines::modulesystem::ares::Handle;
use crate::profile::given::{in_main, Given};
use crate::profile::libs::byaml::iter::ByamlIter;

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// The static holding SplSceneMgr, and its change request: (mgr, const char* const* name, u32 flags).
    pub instance: usize,
    pub change: usize,
    /// While set (SplSceneMgr + this byte), a change is under way.
    pub busy: u64,
    /// The engine's scene manager (static), and its flags word whose bit 1 says a change is pending.
    pub engine_instance: usize,
    pub engine_flags: u64,
    /// The game's settings object (static): the next scene's settings (the pointer at + settings_writer), which point at
    /// their versus settings (the pointer at + versus), behind the lock at + lock, taken and given back with lock /
    /// unlock.
    pub settings: usize,
    pub settings_writer: u64,
    pub versus: u64,
    pub lock: u64,
    pub lock_fn: usize,
    pub unlock_fn: usize,
    /// In the versus settings: mode, rule and time (seconds); the walk-through mode and Turf War's rule.
    pub mode: u64,
    pub rule: u64,
    pub time: u64,
    pub walk_single: u32,
    pub turf_war: u32,
    pub walk_time: u32,
    /// The game's versus stages by their scenes' names: the menu bar, made before the game can read a file, lists them.
    pub stages: &'static [&'static str],
    /// The table of the versus stages, a row for each by its scene's name (RomFS path, without ".zs").
    pub stage_table: &'static str,
}

pub static AT: Given<At> = Given::new();

/// The versus stages a walk-through can load: the game's, then, once its table was read, the rows a mod adds to that. One
/// keeps its place in the list, which the menu knows it by.
pub fn stages() -> &'static [&'static str] {
    static ALL: OnceLock<Vec<&'static str>> = OnceLock::new();
    static ASKED: AtomicBool = AtomicBool::new(false);
    if ALL.get().is_none() && !ASKED.swap(true, Ordering::Relaxed) {
        crate::profile::game_thread::post(|| {
            if let Some(stages) = read_stages() {
                let _ = ALL.set(stages);
            }
        });
    }
    ALL.get().map_or(AT.get().map_or(&[], |a| a.stages), Vec::as_slice)
}

fn read_stages() -> Option<Vec<&'static str>> {
    let at = AT.get()?;
    let table = Handle::load(at.stage_table)?;
    let rows = ByamlIter::new(table.data()).ok()?;
    let name = |i| -> Option<&'static str> {
        let row = rows.try_get_iter_by_index(i).ok()??;
        let name = row.try_get_string_by_key("__RowId").ok()??;
        (!at.stages.contains(&name)).then(|| &*name.to_string().leak())
    };
    Some(at.stages.iter().copied().chain((0..rows.get_size().ok()?).filter_map(name)).collect())
}

/// Walks the versus stage `scene` alone, as the Plaza's Recon does. On the game's thread. False if a change is under way
/// or the game is not ready for one.
pub fn walk_stage(scene: &'static str) -> bool {
    let Some(a) = AT.get() else { return false };
    let Some(mgr) = read_u64(in_main(a.instance)).filter(|&m| m != 0) else { return false };
    let engine = read_u64(in_main(a.engine_instance)).filter(|&m| m != 0);
    let pending = engine.and_then(|e| read_u32(e + a.engine_flags)).is_none_or(|f| f & 2 != 0);
    if pending || read_u32(mgr + a.busy).is_none_or(|b| b & 0xff != 0) {
        return false;
    }
    let Some(settings) = read_u64(in_main(a.settings)).filter(|&s| s != 0) else { return false };
    // The next scene's settings object, and in it the pointer to its versus settings.
    let Some(next) = read_u64(settings + a.settings_writer).filter(|&v| v != 0) else { return false };
    let Some(versus) = read_u64(next + a.versus).filter(|&v| v != 0) else { return false };
    let name = std::ffi::CString::new(scene).unwrap();
    let text = name.as_ptr() as u64;
    // SAFETY: the game's lock, settings and scene request, on its thread, with a name that outlives the call (the manager
    // copies it).
    unsafe {
        crate::guest::call(in_main(a.lock_fn) as usize, &[settings + a.lock]);
        write_u32(versus + a.rule, a.turf_war);
        write_u32(versus + a.mode, a.walk_single);
        write_u32(versus + a.time, a.walk_time);
        crate::guest::call(in_main(a.unlock_fn) as usize, &[settings + a.lock]);
        crate::guest::call(in_main(a.change) as usize, &[mgr, &raw const text as u64, 1]);
    }
    println!("[+] Scene: walking {scene} (solo walk-through)");
    true
}
