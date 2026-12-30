// sead: Nintendo's standard library, in the library's own folders.

pub mod codec;
pub mod gfx;
#[cfg(nx_runtime)]
pub mod heap;
#[cfg(nx_runtime)]
pub mod hostio;
pub mod math;
pub mod resource;
