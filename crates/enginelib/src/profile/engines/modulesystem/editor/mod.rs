// The editor of ModuleSystem games: what it lists of the running game (the parameter::env objects of each model scene,
// through the scene slots and each scene's EnvObjMgr, and the actors placed from the map files), what it asks of it, how it
// finds what is under the mouse (picking), its document of map entries (document, journal), edit mode (session), and its
// windows (ui, host/workspace). What it does with one of the engine's classes is with that class.

pub mod debug_draw;
pub mod depths_light;
pub mod files;
pub mod reset;
pub mod main_view;
pub mod objects;
pub mod new_stage;
pub mod picking;
pub mod session;
pub mod systems;
pub mod test_run;

// The editor's windows in the workspace. The rest of the editor uses no imgui and no host code, and no files but the mod's.
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub mod ui;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod actor_panel;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub mod changes;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod document;
mod env_sets;
/// The changes of all kinds, in order.
mod undo;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod gizmo;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
mod palette;

use crate::profile::engines::modulesystem::engine::system::map_edit_pause;
use crate::profile::engines::modulesystem::terrain::sculpt;
use crate::profile::given::Given;

/// What the player knows an actor type as, by the game's profile.
static KNOWN_AS: Given<fn(&str) -> Option<String>> = Given::new();

/// Sets the editor up for the running game (once, by the game's profile).
pub fn install(known_as: fn(&str) -> Option<String>) {
    KNOWN_AS.give(known_as);
    crate::profile::game_thread::each_frame(map_edit_pause::update);
    crate::profile::game_thread::between_frames(sculpt::step);
    crate::profile::game_thread::each_frame(crate::profile::engines::modulesystem::terrain::ground_collision::apply_while_frozen);
    #[cfg(nx_runtime)]
    test_run::install();
}

/// Whether the running game has the editor.
pub fn is_installed() -> bool {
    KNOWN_AS.get().is_some()
}
