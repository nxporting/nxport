// game::scene: the systems of the game's scene, each at a number of its own.

#[path = "BancLoadMgr.rs"]
pub mod banc_load_mgr;
#[path = "NavMeshMgr.rs"]
pub mod nav_mesh_mgr;
#[path = "StaticCompoundBodyMgr.rs"]
pub mod static_compound_body_mgr;
pub mod system_registry;
#[path = "WarpMgr.rs"]
pub mod warp_mgr;
