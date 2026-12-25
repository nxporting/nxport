// Libraries games link whatever their engine: Nintendo's agl graphics library (parameters, environment objects, the
// labels its editor gave parameters, its developer drawing, its debug camera), its gsys scene library (environment
// sets), nn::ui2d layouts, sead's archives, hash and math constants, the BYML iterator and writer, Havok's compound
// shapes and Phive's static compound sets.
pub mod aamp_res;
pub mod aamp_writer;
#[cfg(nx_runtime)]
pub mod agl;
#[cfg(nx_runtime)]
pub mod agl_dev_tools;
#[cfg(nx_runtime)]
pub mod agl_labels;
#[cfg(nx_runtime)]
pub mod agl_renderer;
pub mod byaml;
pub mod byaml_writer;
#[cfg(nx_runtime)]
pub mod gsys;
#[cfg(nx_runtime)]
pub mod hknp_compound_shape;
#[cfg(nx_runtime)]
pub mod phive_static_compound;
pub mod sarc;
pub mod sarc_writer;
#[cfg(nx_runtime)]
pub mod sead_archive_res;
pub mod sead_hash_crc32;
pub mod sead_math;
pub mod sead_projection;
pub mod sead_projection_aspect;
pub mod ui2d;
#[cfg(nx_runtime)]
pub mod ui2d_screen_shape;
