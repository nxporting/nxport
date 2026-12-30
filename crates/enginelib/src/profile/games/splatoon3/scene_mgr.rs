// The game's scene manager (SplSceneMgr): a scene change by name, as the game's sequences ask for one. Loading a versus
// stage alone is the Plaza's solo walk-through (Recon): the versus settings say walk-through, Turf War and an hour, then
// the stage's scene is asked for.

use crate::guest::memory::{read_u32, read_u64, write_u32};
use crate::profile::given::{in_main, Given};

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
    /// The versus stages' scene names, and the table with a row for each (RomFS path, without ".zs").
    pub stages: &'static [&'static str],
    pub stage_table: &'static str,
}

pub static AT: Given<At> = Given::new();

/// The versus stages a walk-through can load: the game's, then those made in the editor.
pub fn stages() -> &'static [&'static str] {
    static ALL: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    let Some(a) = AT.get() else { return &[] };
    // Not known yet while the game's profile is being set up.
    if crate::profile::engines::modulesystem::engine::banc::bcett::STORAGE.get().is_none() {
        return a.stages;
    }
    ALL.get_or_init(|| {
        let made = crate::profile::engines::modulesystem::editor::new_stage::made_here(a.stage_table);
        a.stages.iter().copied().chain(made.into_iter().map(|n| &*n.leak())).collect()
    })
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
