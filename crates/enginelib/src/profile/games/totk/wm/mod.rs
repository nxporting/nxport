// wm: the game's world manager (weather, time of day, climate; data under WorldMgr/ in RomFS).

#[path = "Module.rs"]
pub mod module;
pub mod blood_moon;
#[cfg(nx_runtime)]
pub mod weather;
