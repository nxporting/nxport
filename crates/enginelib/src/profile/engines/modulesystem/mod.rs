// ModuleSystem (Nintendo EPD's current engine: TotK, Splatoon 3): the classes its games share, in the engine's own
// namespaces (engine/, terrain/, ares), and the map editor's part (editor/). Each game's profile gives the addresses and
// layouts of its version.

#[cfg(nx_native)]
pub mod ares;
#[cfg(nx_native)]
pub mod banc_module;
#[cfg(nx_native)]
pub mod editor;
#[cfg(nx_native)]
pub mod engine;
#[cfg(nx_native)]
pub mod placement_mgr;
#[cfg(nx_native)]
pub mod pre_actor;
#[cfg(nx_native)]
pub mod pre_actor_renderer;
#[cfg(nx_native)]
pub mod reference_position;
#[cfg(nx_native)]
pub mod terrain;
