// agl: buffers and textures.

#[cfg(nx_runtime)]
#[path = "aglGPUMemBlock.rs"]
pub mod gpu_mem_block;
#[cfg(nx_runtime)]
#[path = "aglIndexStream.rs"]
pub mod index_stream;
pub mod texture_data;
#[cfg(nx_runtime)]
#[path = "aglVertexBuffer.rs"]
pub mod vertex_buffer;
