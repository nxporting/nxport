// Dear ImGui on the host. Metal draws it on macOS and iOS (the overlays), an AppKit view feeds it input on macOS; on Windows
// SDL3 does both for the builder's windows, and the Vulkan backend draws the game's.

#[cfg(target_os = "macos")]
pub use dear_imgui_rs as imgui;

#[cfg(any(nx_native, windows))]
pub mod cards;
#[cfg(target_os = "macos")]
pub mod controls;
#[cfg(any(nx_native, windows))]
pub mod font;
#[cfg(any(nx_native, windows))]
mod graph_layout;
#[cfg(any(nx_native, windows))]
pub mod node_canvas;
#[cfg(any(nx_native, windows))]
pub mod node_graph;
#[cfg(nx_native)]
pub mod renderer;
#[cfg(windows)]
pub mod sdl;
#[cfg(windows)]
pub mod sdl_library;
#[cfg(any(nx_native, windows))]
pub mod theme;
#[cfg(target_os = "macos")]
pub mod viewports;
#[cfg(windows)]
pub mod viewports_sdl;
#[cfg(target_os = "macos")]
pub mod window;
