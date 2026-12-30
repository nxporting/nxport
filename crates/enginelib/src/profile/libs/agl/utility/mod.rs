// agl::utl: its parameters, their files and its developer drawing.

#[cfg(nx_runtime)]
#[path = "aglDevTools.rs"]
pub mod dev_tools;
#[cfg(nx_runtime)]
pub mod labels;
#[cfg(nx_runtime)]
#[path = "aglParameter.rs"]
pub mod parameter;
pub mod parameter_writer;
#[path = "aglResParameter.rs"]
pub mod res_parameter;
pub mod texture_data_png;
