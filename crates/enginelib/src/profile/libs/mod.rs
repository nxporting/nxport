// Libraries games link whatever their engine: Nintendo's agl graphics library (parameters, environment objects, the
// labels its editor gave parameters, its developer drawing, its debug camera), its gsys scene library (environment
// sets), nn::ui2d layouts, sead's archives and its hash, the BYML iterator and writer.
#[cfg(nx_native)]
pub mod agl;
#[cfg(nx_native)]
pub mod agl_camera_control;
#[cfg(nx_native)]
pub mod agl_debug_camera;
#[cfg(nx_native)]
pub mod agl_dev_tools;
#[cfg(nx_native)]
pub mod agl_labels;
pub mod byaml;
pub mod byaml_writer;
#[cfg(nx_native)]
pub mod gsys;
#[cfg(nx_native)]
pub mod gsys_model_scene;
#[cfg(nx_native)]
pub mod sead_archive_res;
pub mod sead_hash_crc32;
pub mod ui2d;
