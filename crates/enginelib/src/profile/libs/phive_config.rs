// Phive's config, loaded from Phive/Config/PhiveConfig.byml: among its tables the collision layers of bodies and of
// sensors and the nav mesh materials, each with the name and the display colour the config gives it.

use crate::guest::memory::{read_cstr, read_u32, read_u64};
use crate::profile::given::Given;

/// Phive's config.
#[derive(Clone, Copy, PartialEq)]
pub struct PhiveConfig(pub u64);

/// A layer table: bodies' (LayerEntityCollection), sensors' (LayerSensorCollection) or nav mesh faces'
/// (NavMeshMaterialCollection).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layers {
    Entity,
    Sensor,
    NavMeshMaterial,
}

/// A layer: its name and display colour (RGBA).
#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub color: [f32; 4],
}

impl PhiveConfig {
    // Members.

    /// The layers of a table, in index order.
    pub fn layers(&self, which: Layers) -> Vec<Layer> {
        let Some(at) = AT.get() else { return Vec::new() };
        let Some((names, colors)) = (match which {
            Layers::Entity => Some((at.entity_names, at.entity_colors)),
            Layers::Sensor => Some((at.sensor_names, at.sensor_colors)),
            Layers::NavMeshMaterial => at.nav_mesh_material_names.zip(at.nav_mesh_material_colors),
        }) else { return Vec::new() };
        // Each a buffer: its count, then its array (of names, of sead::Color4f).
        let (Some(count), Some(array)) = (read_u32(self.0 + names), read_u64(self.0 + names + 8)) else { return Vec::new() };
        let color_count = read_u32(self.0 + colors).unwrap_or(0);
        let color_array = read_u64(self.0 + colors + 8).unwrap_or(0);
        (0..u64::from(count))
            .map(|i| {
                let name = read_u64(array + i * 8).and_then(|p| read_cstr(p, 256)).unwrap_or_default();
                let color = (i < u64::from(color_count))
                    .then(|| {
                        let c = color_array + i * 16;
                        let f = |o: u64| read_u32(c + o).map(f32::from_bits);
                        Some([f(0)?, f(4)?, f(8)?, f(12)?])
                    })
                    .flatten()
                    .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                Layer { name, color }
            })
            .collect()
    }
}

/// Where a version keeps its members.
pub struct At {
    /// The layer tables: names, colours.
    pub entity_names: u64,
    pub entity_colors: u64,
    pub sensor_names: u64,
    pub sensor_colors: u64,
    /// The nav mesh material table, where the game has one.
    pub nav_mesh_material_names: Option<u64>,
    pub nav_mesh_material_colors: Option<u64>,
}

pub static AT: Given<At> = Given::new();
