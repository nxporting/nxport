// terrain: the terrain module's tiles (heights, materials, normal maps), their editing, and its editor camera.

pub mod ground_collision;
pub mod ground_materials;
pub mod ground_palette;
pub mod height_edit;
#[path = "HeightMapResource.rs"]
pub mod height_map_resource;
pub mod height_save;
pub mod image_resource;
pub mod material_edit;
#[path = "MaterialMapResource.rs"]
pub mod material_map_resource;
pub mod material_save;
pub mod material_table;
pub mod mesh_refine;
pub mod normal_map;
pub mod sculpt;
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
pub mod sculpt_panel;
#[path = "TerrainEditCamera.rs"]
pub mod terrain_edit_camera;
pub mod tile_tree;
