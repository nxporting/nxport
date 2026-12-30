// The terrain module (namespace terrain).

pub mod terrain_edit_camera;
// The terrain module's editor camera. The module makes an actor named TerrainEditCamera, registers it with the camera
// manager and gives it the main view while the editor is used; retail games do not have that actor, so here the module
// makes it of RECCamera, a camera actor they have that is as plain.

pub mod height_map_resource;
pub mod image_resource;
pub mod material_map_resource;
pub mod material_table;
pub mod normal_map;
pub mod tile_tree;
