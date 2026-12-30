// Rumble on the host's controllers, with the same functions on every host.

#[cfg(nx_native)]
mod core_haptics;
#[cfg(not(nx_native))]
mod sdl;

#[cfg(nx_native)]
pub use core_haptics::*;
#[cfg(not(nx_native))]
pub use sdl::*;
