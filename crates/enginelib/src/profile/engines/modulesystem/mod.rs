// ModuleSystem (Nintendo EPD's current engine: TotK, Splatoon 3): what its games share. The in-engine editor's backend
// reads the live game here; each game's profile supplies the addresses it needs for its version.

#[cfg(nx_native)]
mod actor_category;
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
pub mod main_view;
#[cfg(nx_native)]
pub mod editor;
#[cfg(nx_native)]
pub mod editor_camera;
#[cfg(nx_native)]
pub mod game_tool;
#[cfg(nx_native)]
pub mod pause;
#[cfg(nx_native)]
pub mod picking;
#[cfg(nx_native)]
pub mod placing;
#[cfg(nx_native)]
pub mod pre_actor;
#[cfg(nx_native)]
pub mod reference_position;
#[cfg(nx_native)]
pub mod stand_in;
#[cfg(nx_native)]
pub mod starting;
#[cfg(nx_native)]
pub mod time_rate;
