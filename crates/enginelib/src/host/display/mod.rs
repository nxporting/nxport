// The game's window, with the same functions on every host.

#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
pub mod ios_env;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(not(nx_native))]
mod sdl;

#[cfg(target_os = "ios")]
pub use ios::*;
#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(not(nx_native))]
pub use sdl::*;
