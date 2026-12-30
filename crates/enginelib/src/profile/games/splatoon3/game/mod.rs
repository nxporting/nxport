// game: the part of Splatoon 3's own code that is not Splatoon's alone.

#[cfg(nx_runtime)]
pub mod camera_module;
#[path = "LocatorInfo.rs"]
pub mod locator_info;
pub mod sequence_interrupt;
