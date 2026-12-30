// Phive's config, loaded from Phive/Config/PhiveConfig.byml: among its tables the collision layers of bodies and of
// sensors and the nav mesh materials, each with the name and the display colour the config gives it.

use crate::guest::memory::{read_cstr, read_u32, read_u64};
use crate::profile::given::Given;

/// Phive's config.
#[derive(Clone, Copy, PartialEq)]
pub struct PhiveConfig(pub u64);

/// A layer table: bodies' (LayerEntityCollection) and their sublayers (SubLayerEntityCollection), sensors'
/// (LayerSensorCollection), nav mesh faces' (NavMeshMaterialCollection) or the kinds of character that walk on them
/// (NavMeshCharacterTypeCollection).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layers {
    Entity,
    SubEntity,
    Sensor,
    NavMeshMaterial,
    NavMeshCharacter,
}

/// What a nav mesh material is to a kind of character, by its cost scale.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Passage {
    /// Walked on, at this many times the distance.
    Cost(f32),
    /// Never entered from another material: only walked on, and left, by one that stands on it already.
    LeaveOnly,
    Closed,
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
        let (names, colors) = match which {
            Layers::Entity => (at.entity_names, at.entity_colors),
            Layers::SubEntity => match at.sub_entity {
                Some(s) => s,
                None => return Vec::new(),
            },
            Layers::Sensor => (at.sensor_names, at.sensor_colors),
            Layers::NavMeshMaterial => match at.nav_mesh_materials {
                Some(m) => m,
                None => return Vec::new(),
            },
            Layers::NavMeshCharacter => match &at.nav_mesh_characters {
                Some(c) => (c.names, c.colors),
                None => return Vec::new(),
            },
        };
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

    /// What each nav mesh material is to the kind of character `character` (CostScaleTable), as the pathfinding reads it.
    pub fn passages(&self, character: usize) -> Vec<Passage> {
        let Some(table) = AT.get().and_then(|at| at.nav_mesh_characters.as_ref()).map(|c| self.0 + c.cost_scales) else { return Vec::new() };
        // Its width (materials) and height (characters), then its rows.
        let (Some(width), Some(height), Some(rows)) = (read_u32(table), read_u32(table + 4), read_u64(table + 8)) else { return Vec::new() };
        if character >= height as usize {
            return Vec::new();
        }
        let row = rows + character as u64 * u64::from(width) * 4;
        (0..u64::from(width)).map_while(|m| read_u32(row + m * 4)).map(|bits| Passage::of(f32::from_bits(bits))).collect()
    }
}

impl Passage {
    fn of(scale: f32) -> Self {
        match scale {
            s if s.is_infinite() => Passage::Closed,
            s if s < 0.0 => Passage::LeaveOnly,
            s => Passage::Cost(s),
        }
    }
}

/// The kinds of character of the nav mesh: their names and colours, and the scales of what each material costs each.
pub struct NavMeshCharacters {
    pub names: u64,
    pub colors: u64,
    pub cost_scales: u64,
}

/// Where a version keeps its members.
pub struct At {
    /// The layer tables: names, colours.
    pub entity_names: u64,
    pub entity_colors: u64,
    pub sensor_names: u64,
    pub sensor_colors: u64,
    /// The bodies' sublayers' names and colours, where the version's are known.
    pub sub_entity: Option<(u64, u64)>,
    /// Its nav mesh materials' names and colours, where the version's are known.
    pub nav_mesh_materials: Option<(u64, u64)>,
    /// The kinds of character that walk on it, where the version's are known.
    pub nav_mesh_characters: Option<NavMeshCharacters>,
}

pub static AT: Given<At> = Given::new();
