// ModuleSystem (Nintendo EPD's current engine: TotK, Splatoon 3): the classes its games share, in the engine's own
// namespaces (engine/, terrain/, ares), and the map editor's part (editor/). Each game's profile gives the addresses and
// layouts of its version.

#[cfg(nx_runtime)]
pub mod ares;
#[cfg(nx_runtime)]
pub mod editor;
#[cfg(nx_runtime)]
pub mod engine;
#[cfg(nx_runtime)]
pub mod gmd;
#[cfg(nx_runtime)]
pub mod pp;
#[cfg(nx_runtime)]
pub mod scene;
#[cfg(nx_runtime)]
pub mod terrain;
