// The overlays, and the switches the menus set. Where guest code is lifted the Vulkan backend draws them.

#[cfg(not(nx_native))]
mod lifted;
#[cfg(nx_native)]
mod metal;

#[cfg(not(nx_native))]
pub use lifted::*;
#[cfg(nx_native)]
pub use metal::*;
