// agl: Nintendo's graphics library.

#[cfg(nx_runtime)]
pub mod gpu_mem_block;
#[cfg(nx_runtime)]
pub mod index_stream;
pub mod lyr;
pub mod texture_data;
pub mod utl;
#[cfg(nx_runtime)]
pub mod vertex_buffer;
