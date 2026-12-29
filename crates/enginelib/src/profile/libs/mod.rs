// Libraries games link whatever their engine: Nintendo's agl graphics library (parameters, environment objects, the
// labels its editor gave parameters, its developer drawing, its debug camera, its GPU memory, vertex buffers and index
// streams), its gsys scene library (environment sets), nn::ui2d layouts, sead's archives, ExpHeap, hash and math
// constants, the BYML iterator and writer, Havok's world, shapes and compound shapes, Havok AI's world and nav mesh
// instances, and Phive's system, config, rigid bodies and static compound sets.
pub mod aamp_res;
pub mod aamp_writer;
#[cfg(nx_runtime)]
pub mod agl;
#[cfg(nx_runtime)]
pub mod agl_dev_tools;
#[cfg(nx_runtime)]
pub mod agl_gpu_mem_block;
#[cfg(nx_runtime)]
pub mod agl_index_stream;
#[cfg(nx_runtime)]
pub mod agl_labels;
#[cfg(nx_runtime)]
pub mod agl_renderer;
#[cfg(nx_runtime)]
pub mod agl_vertex_buffer;
pub mod block_codec;
pub mod byaml;
pub mod byaml_writer;
pub mod evfl;
pub mod hk_tagfile;
#[cfg(nx_runtime)]
pub mod gsys;
#[cfg(nx_runtime)]
pub mod hkai_silhouette;
#[cfg(nx_runtime)]
pub mod hkai_world;
pub mod hknp_compound_data;
#[cfg(nx_runtime)]
pub mod hknp_compound_shape;
#[cfg(nx_runtime)]
pub mod hknp_mesh_shape;
#[cfg(nx_runtime)]
pub mod hknp_mesh_shape_build;
#[cfg(nx_runtime)]
pub mod hknp_mesh_shape_file;
pub mod hknp_shape;
#[cfg(nx_runtime)]
pub mod hknp_world;
pub mod msbt;
#[cfg(nx_runtime)]
pub mod phive_config;
pub mod phive_nav_mesh_mgr;
pub mod phive_static_compound_file;
#[cfg(nx_runtime)]
pub mod phive_rigid_body;
#[cfg(nx_runtime)]
pub mod phive_static_compound;
#[cfg(nx_runtime)]
pub mod phive_system;
pub mod png_file;
pub mod sarc_writer;
#[cfg(nx_runtime)]
pub mod sead_archive_res;
#[cfg(nx_runtime)]
pub mod sead_exp_heap;
pub mod sead_hash_crc32;
pub mod sead_math;
pub mod sead_projection;
pub mod sead_projection_aspect;
pub mod ui2d;
#[cfg(nx_runtime)]
pub mod ui2d_screen_shape;
pub mod texture_files;
