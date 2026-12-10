// Libraries games link whatever their engine: Nintendo's agl graphics library (parameters, environment objects, the
// labels its editor gave parameters, its developer drawing), its gsys scene library (environment sets), nn::ui2d layouts.
#[cfg(nx_native)]
pub mod agl;
#[cfg(nx_native)]
pub mod agl_dev_tools;
#[cfg(nx_native)]
pub mod agl_labels;
#[cfg(nx_native)]
pub mod gsys;
pub mod ui2d;
