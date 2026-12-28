// The NVN graphics API as the guest sees it: object state, texture layouts, recorded command buffers and shader
// programs. Execution belongs to the GPU backends (crate::gpu::metal, crate::gpu::vulkan).

pub mod api;
pub mod cmd;
pub(crate) mod coverage;
pub(crate) mod frame_map;
pub mod layout;
pub mod state;
pub mod viewports;
