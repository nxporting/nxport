// Phive: the physics and nav mesh library over Havok.

#[cfg(nx_runtime)]
pub mod config;
#[cfg(nx_runtime)]
#[path = "RigidBody.rs"]
pub mod rigid_body;
#[cfg(nx_runtime)]
#[path = "StaticCompound.rs"]
pub mod static_compound;
pub mod static_compound_file;
#[cfg(nx_runtime)]
#[path = "System.rs"]
pub mod system;
