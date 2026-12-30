// The game's table of locators (game::LocatorInfoTable, RSDB/LocatorInfo): one row per locator actor type (areas, start
// points, lights, sound shapes: things with no model), its shape (game::LocatorShapeType) and a scale of that shape.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::profile::engines::modulesystem::ares::Handle;
use crate::profile::engines::modulesystem::engine::banc::banc_primitive::{Primitive, Shape, Vec3};
use crate::profile::libs::byaml::iter::ByamlIter;

/// BYML's float node type.
const FLOAT: u8 = 0xd2;

/// A locator type's row.
#[derive(Clone, Debug, PartialEq)]
pub struct Locator {
    /// game::LocatorShapeType's name (Cube, Cone, Sphere, Cylinder, Plane, ConeShift, Hemisphere).
    pub shape: String,
    pub scale: f32,
}

/// The row of locator type `name`. Loads the table the first time: on the game's main thread.
pub fn get(name: &str) -> Option<&'static Locator> {
    static ROWS: OnceLock<HashMap<String, Locator>> = OnceLock::new();
    ROWS.get_or_init(rows).get(name)
}

fn rows() -> HashMap<String, Locator> {
    let Some(table) = AT.get().and_then(|at| Handle::load(at.path)) else { return HashMap::new() };
    let Ok(rows) = ByamlIter::new(table.data()) else { return HashMap::new() };
    let row = |i| -> Option<(String, Locator)> {
        let row = rows.try_get_iter_by_index(i).ok()??;
        let id = row.try_get_string_by_key("__RowId").ok()??.to_string();
        let shape = row.try_get_string_by_key("ShapeType").ok()??.to_string();
        let scale = row
            .get_byaml_data_by_key("Scale")
            .ok()
            .flatten()
            .filter(|d| d.get_type() == FLOAT)
            .map_or(1.0, |d| f32::from_bits(d.get_value()));
        Some((id, Locator { shape, scale }))
    };
    (0..rows.get_size().unwrap_or(0)).filter_map(row).collect()
}

/// Where a version keeps it.
pub struct At {
    /// The table's path (it names the version).
    pub path: &'static str,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();

/// The editor's stand-in for a locator type: its volume as the game's point test (main+0x12496e8 in 1.0.0) has it, in
/// the actor's own space, sized from the placement scale S and the row's scale k (never the position). Round shapes take
/// their radius from S.x alone; cones and cylinders are 2 k S.y tall. A plane has no volume (the test is always false).
pub fn stand_in(name: &str) -> Option<Primitive> {
    let Some(row) = get(name) else {
        // A type the actor table says has no model, and no locator row: no shape (drawn as its axes).
        use crate::profile::engines::modulesystem::engine::rsdb::actor_table;
        return (actor_table::has_model(name) == Some(false)).then(|| Primitive { model: String::new(), shapes: Vec::new(), sized: None, typed: None, fixed: Vec::new() });
    };
    let shape: fn(Vec3, f32) -> Vec<Shape> = match row.shape.as_str() {
        "Cube" => |s, k| vec![Shape::Box { min: s.map(|v| -k * v / 2.0), max: s.map(|v| k * v / 2.0) }],
        "Sphere" => |s, k| vec![Shape::Sphere { center: [0.0; 3], radius: k * s[0] }],
        "Hemisphere" => |s, k| vec![Shape::Hemisphere { center: [0.0; 3], up: [0.0, 1.0, 0.0], radius: k * s[0] }],
        "Cylinder" => |s, k| vec![Shape::Cylinder { a: [0.0; 3], b: [0.0, 2.0 * k * s[1], 0.0], radius: k * s[0] }],
        "Cone" => |s, k| vec![Shape::Cone { base: [0.0; 3], apex: [0.0, 2.0 * k * s[1], 0.0], radius: k * s[0] }],
        "ConeShift" => |s, k| vec![Shape::Cone { base: [0.0, -2.0 * k * s[1], 0.0], apex: [0.0; 3], radius: k * s[0] }],
        _ => |_, _| Vec::new(),
    };
    Some(Primitive { model: row.shape.clone(), shapes: Vec::new(), sized: Some((shape, row.scale)), typed: None, fixed: Vec::new() })
}
