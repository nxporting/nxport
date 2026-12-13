// The map editor: its document of map entries and the files they are saved to, the game operations it uses (backend.rs,
// implemented by the engine's profile), edit mode, and its tools in the workspace (ui.rs, host/workspace).

pub mod backend;
#[cfg(nx_native)]
pub mod bcett;
pub mod byml;
pub mod output;
pub mod session;


// The editor's windows, drawn by host/overlay.rs. The rest of the editor uses no imgui and no host code, and no files
// but the mod's.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod ui;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod actor_panel;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod document;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod gizmo;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod journal;
