// hknp: Havok's physics.

pub mod compound_data;
#[cfg(nx_runtime)]
#[path = "hknpCompoundShape.rs"]
pub mod compound_shape;
#[cfg(nx_runtime)]
#[path = "hknpMeshShape.rs"]
pub mod mesh_shape;
#[cfg(nx_runtime)]
#[path = "hknpMeshShapeBuild.rs"]
pub mod mesh_shape_build;
#[cfg(nx_runtime)]
pub mod mesh_shape_file;
#[path = "hknpShape.rs"]
pub mod shape;
#[cfg(nx_runtime)]
#[path = "hknpWorld.rs"]
pub mod world;
