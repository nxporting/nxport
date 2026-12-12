// ModuleSystem (Nintendo EPD's current engine: TotK, Splatoon 3): what its games share. The in-engine editor's backend
// reads the live game here; each game's profile supplies the addresses it needs for its version.

#[cfg(nx_native)]
mod actor_pack;
#[cfg(nx_native)]
pub mod ares;
#[cfg(nx_native)]
pub mod banc_primitive;
#[cfg(nx_native)]
pub mod debug_draw;
#[cfg(nx_native)]
pub mod drawn_object;
#[cfg(nx_native)]
pub mod editor;
#[cfg(nx_native)]
pub mod engine;
pub mod main_view;
#[cfg(nx_native)]
pub mod picking;
#[cfg(nx_native)]
pub mod placement_mgr;
#[cfg(nx_native)]
pub mod pre_actor;
#[cfg(nx_native)]
pub mod pre_actor_renderer;
#[cfg(nx_native)]
pub mod reference_position;
#[cfg(nx_native)]
pub mod starting;
#[cfg(nx_native)]
pub mod terrain;
