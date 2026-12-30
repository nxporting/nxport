// An actor type's physics as its pack describes it: the controller set its Physics component names, with the bodies and
// sensors the set makes (layer, motion, mass), the shape of each and what moves it. Read only.

use dear_imgui_rs::Ui;

use crate::profile::engines::modulesystem::engine::actor::actor_pack::ActorPack;
use crate::profile::libs::byaml::byml::Byml;

/// A body or sensor of a controller set.
struct Body {
    name: String,
    file: String,
    layer: String,
    sub_layer: String,
    motion: String,
    /// Mass and motion property (bodies only).
    mass: Option<f32>,
    motion_property: String,
    /// Layers it is set to hit in place of its layer's (a named mask).
    hit_mask: String,
    shape_name: String,
    /// Each part of its shape, and the shape's file.
    shape: Vec<String>,
    shape_file: String,
    /// What it follows.
    follows: String,
}

/// An actor type's physics.
pub struct Physics {
    controller_set: String,
    entities: Vec<Body>,
    sensors: Vec<Body>,
    /// The bodies of its character controller.
    characters: Vec<Body>,
}

/// The keys of a rigid body file that differ between bodies and sensors.
struct Keys {
    bodies: &'static str,
    controllers: &'static str,
    layer: &'static str,
    sub_layer: &'static str,
}

const ENTITY: Keys = Keys {
    bodies: "RigidBodyEntityNamePathAry",
    controllers: "ControllerEntityNamePathAry",
    layer: "LayerEntity",
    sub_layer: "SubLayerEntity",
};
const SENSOR: Keys = Keys {
    bodies: "RigidBodySensorNamePathAry",
    controllers: "ControllerSensorNamePathAry",
    layer: "LayerSensor",
    sub_layer: "SubLayerSensor",
};
const CHARACTER: Keys = Keys { bodies: "MatterRigidBodyNamePathAry", ..ENTITY };

impl Physics {
    /// The physics of the component file `reference` (engine::component::PhysicsParam), if it names a controller set. On the
    /// game's thread.
    pub fn read(pack: &ActorPack, reference: &str) -> Option<Physics> {
        let set = text(pack, reference, "ControllerSetPath").filter(|s| !s.is_empty())?;
        let bodies = |keys: &Keys| {
            let controllers = controllers(pack, &set, keys.controllers);
            let read = |(name, file): (String, String)| body(pack, &set, keys, name, file, &controllers);
            named_paths(pack, &set, keys.bodies).into_iter().map(read).collect()
        };
        Some(Physics { entities: bodies(&ENTITY), sensors: bodies(&SENSOR), characters: bodies(&CHARACTER), controller_set: pack.path(&set) })
    }

    pub fn draw(&self, ui: &Ui) {
        ui.text_disabled(&self.controller_set);
        for (kind, bodies) in [("Entity", &self.entities), ("Character", &self.characters), ("Sensor", &self.sensors)] {
            for (i, b) in bodies.iter().enumerate() {
                let _id = ui.push_id(format!("{kind}{i}").as_str());
                let open = ui.tree_node(format!("{kind}  {}  ({})###body", b.name, b.layer));
                if ui.is_item_hovered() {
                    ui.tooltip_text(&b.file);
                }
                if open.is_some() {
                    b.draw(ui);
                }
            }
        }
    }

    pub fn count(&self) -> usize {
        self.entities.len() + self.sensors.len() + self.characters.len()
    }
}

impl Body {
    fn draw(&self, ui: &Ui) {
        let line = |name: &str, value: &str| {
            if !value.is_empty() {
                ui.text_wrapped(format!("{name}: {value}"));
            }
        };
        line("Layer", &self.layer);
        line("Sublayer", &self.sub_layer);
        line("Motion", &self.motion);
        if let Some(m) = self.mass {
            line("Mass", &m.to_string());
        }
        line("Motion property", &self.motion_property);
        line("Hits", &self.hit_mask);
        line("Follows", &self.follows);
        line("Shape", &self.shape_name);
        if !self.shape_file.is_empty() && ui.is_item_hovered() {
            ui.tooltip_text(&self.shape_file);
        }
        for part in &self.shape {
            ui.bullet_text(part);
        }
    }
}

fn body(pack: &ActorPack, set: &str, keys: &Keys, name: String, file: String, controllers: &[(String, String)]) -> Body {
    let of = |key: &str| text(pack, &file, key).unwrap_or_default();
    // A character's body names a shape per state.
    let shape_names: Vec<String> = match pack.inherited(&file, &|d| d.get("ShapeNames").cloned()) {
        Some(Byml::Array(names)) => names.iter().filter_map(|n| n.as_str().map(str::to_string)).collect(),
        _ => vec![of("ShapeName")],
    };
    let shapes = named_paths(pack, set, "ShapeNamePathAry");
    let files: Vec<&String> = shape_names.iter().filter_map(|n| Some(&shapes.iter().find(|s| s.0 == *n)?.1)).collect();
    Body {
        layer: of(keys.layer),
        sub_layer: of(keys.sub_layer),
        motion: of("MotionType"),
        mass: pack.inherited(&file, &|d| d.get("Mass").cloned()).and_then(|m| m.as_f32()),
        motion_property: of("MotionProperty"),
        hit_mask: of("EnableLayerHitMask"),
        shape: files.iter().flat_map(|f| shape_parts(pack, f)).collect(),
        shape_file: files.iter().map(|f| pack.path(f)).collect::<Vec<_>>().join("\n"),
        shape_name: shape_names.join(", "),
        follows: controllers.iter().find(|c| c.0 == name).map_or(String::new(), |c| c.1.clone()),
        file: pack.path(&file),
        name,
    }
}

/// What a shape file's shapes are, one line for each.
fn shape_parts(pack: &ActorPack, file: &str) -> Vec<String> {
    let mut out = Vec::new();
    for path in pack.chain(file) {
        let Some(doc) = pack.doc(&path).or_else(|| ActorPack::resident_doc(&path)) else { continue };
        for (kind, units) in doc.as_dict().into_iter().flatten() {
            for unit in units.as_array().into_iter().flatten().filter(|u| u.as_dict().is_some()) {
                out.push(format!("{kind}{}", unit_text(unit)));
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

/// A shape's size, mesh file and materials, by the names its file gives them.
fn unit_text(unit: &Byml) -> String {
    let mut out = String::new();
    for (key, value) in unit.as_dict().into_iter().flatten() {
        let value = match value {
            // What the game's tools computed from the rest.
            _ if key == "AutoCalc" => continue,
            Byml::String(s) if !s.is_empty() => s.clone(),
            Byml::Array(a) => a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", "),
            v => match (v.as_f32(), vector(v)) {
                (Some(f), _) => format!("{f:.3}"),
                (_, Some([x, y, z])) => format!("{x:.3} {y:.3} {z:.3}"),
                _ => continue,
            },
        };
        if !value.is_empty() {
            out.push_str(&format!("  {key} {value}"));
        }
    }
    out
}

fn vector(v: &Byml) -> Option<[f32; 3]> {
    Some([v.get("X")?.as_f32()?, v.get("Y")?.as_f32()?, v.get("Z")?.as_f32()?])
}

/// The controllers of a set by the name of the body each moves, with what the body follows.
fn controllers(pack: &ActorPack, set: &str, key: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (_, file) in named_paths(pack, set, key) {
        let units = pack.inherited(&file, &|d| d.get("RigidBodyControllerUnitAry").cloned());
        for unit in units.as_ref().and_then(Byml::as_array).into_iter().flatten() {
            let Some(name) = unit.get("Name").and_then(Byml::as_str) else { continue };
            let of = |k: &str| unit.get(k).and_then(Byml::as_str).filter(|s| !s.is_empty());
            let on = |k: &str| matches!(unit.get(k), Some(Byml::Bool(true)));
            let follows = match (of("TrackingBoneName"), of("TrackingEntityAlias")) {
                (Some(bone), _) => format!("bone {bone}"),
                (_, Some(entity)) if on("IsTrackingEntity") => format!("body {entity}"),
                _ if on("IsTrackingActor") => "the actor".to_string(),
                _ => String::new(),
            };
            out.push((name.to_string(), follows));
        }
    }
    out
}

/// A list of (Name, FilePath) of a controller set, from the nearest file that has it.
fn named_paths(pack: &ActorPack, set: &str, key: &str) -> Vec<(String, String)> {
    let list = pack.inherited(set, &|d| d.get(key).cloned());
    let pair = |v: &Byml| {
        let file = v.get("FilePath")?.as_str().filter(|f| !f.is_empty())?;
        Some((v.get("Name")?.as_str()?.to_string(), file.to_string()))
    };
    list.as_ref().and_then(Byml::as_array).into_iter().flatten().filter_map(pair).collect()
}

/// A text of the file `reference` names, or of the nearest file it takes values from.
fn text(pack: &ActorPack, reference: &str, key: &str) -> Option<String> {
    pack.inherited(reference, &|d| d.get(key).cloned())?.as_str().map(str::to_string)
}

