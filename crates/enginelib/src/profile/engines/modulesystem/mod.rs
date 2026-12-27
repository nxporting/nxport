// ModuleSystem (Nintendo EPD's current engine: TotK, Splatoon 3): the classes its games share, in the engine's own
// namespaces (engine/, terrain/, ares), and the map editor's part (editor/). Each game's profile gives the addresses and
// layouts of its version.

#[cfg(nx_runtime)]
pub mod actor_rendering_proxy;
#[cfg(nx_runtime)]
pub mod ares;
#[cfg(nx_runtime)]
pub mod banc_module;
#[cfg(nx_runtime)]
pub mod editor;
#[cfg(nx_runtime)]
pub mod hud_switch;
#[cfg(nx_runtime)]
pub mod engine;
#[cfg(nx_runtime)]
pub mod placement_mgr;
#[cfg(nx_runtime)]
pub mod pre_actor;
#[cfg(nx_runtime)]
pub mod pre_actor_renderer;
#[cfg(nx_runtime)]
pub mod reference_position;
#[cfg(nx_runtime)]
pub mod terrain;
