// The map editor's primitive models. An actor type the editor showed as a primitive (areas, anchors, navigation-mesh
// cutters: things with no model of their own) names one in its actor parameters (Components.BancPrimitiveModelComponentRef,
// directly or through its $parent chain). The component files themselves stay with the editor; the shape and size come
// from the actor's own physics shape (Phive ShapeParam), in the actor's local space before its placement scale.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::actor_pack::{file, game_file, ActorPack, Files};
use crate::editor::formats::byml::Byml;

pub type Vec3 = [f32; 3];

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Box { min: Vec3, max: Vec3 },
    Sphere { center: Vec3, radius: f32 },
    /// A cylinder between the centres of its two ends.
    Cylinder { a: Vec3, b: Vec3, radius: f32 },
    /// A capsule between the centres of its two half-spheres.
    Capsule { a: Vec3, b: Vec3, radius: f32 },
}

/// An actor type's primitive model: the model the editor named and the physics shape it stands for.
#[derive(Debug)]
pub struct Primitive {
    pub model: String,
    pub shapes: Vec<Shape>,
}

/// The actor parameters' key naming the editor's primitive model.
const PRIMITIVE_KEY: &str = "BancPrimitiveModelComponentRef";

static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Primitive>>>>> = OnceLock::new();

/// The primitive model of actor type `name`, None if the editor showed it some other way (or its pack is unreadable).
/// Reads the actor's pack the first time (host file reads: not on a render thread).
pub fn lookup(name: &str) -> Option<Arc<Primitive>> {
    let cache = CACHE.get_or_init(Default::default);
    if let Some(p) = cache.lock().unwrap().get(name) {
        return p.clone();
    }
    let p = read(name, &game_file).map(Arc::new);
    cache.lock().unwrap().insert(name.to_string(), p.clone());
    p
}

/// Whether `name` was looked up already (lookup then costs nothing).
pub fn known(name: &str) -> bool {
    CACHE.get().is_some_and(|c| c.lock().unwrap().contains_key(name))
}

/// An actor type's primitive model from its pack; `files` reads a RomFS-relative game file.
fn read(name: &str, files: Files) -> Option<Primitive> {
    let pack = ActorPack::open(name, files)?;
    let component = |k: &'static str| move |d: &Byml| d.get("Components").and_then(|c| c.get(k)).cloned();
    let Some(Byml::String(model)) = pack.inherited(pack.actor(), &component(PRIMITIVE_KEY)) else { return None };
    let model = model.rsplit('/').next().unwrap_or(&model).split('.').next().unwrap_or_default().to_string();
    let shapes = (|| {
        let Byml::String(physics) = pack.inherited(pack.actor(), &component("PhysicsRef"))? else { return None };
        let Byml::String(set) = pack.inherited(file(&physics), &|d| d.get("ControllerSetPath").cloned())? else { return None };
        let Byml::Array(paths) = pack.inherited(file(&set), &|d| d.get("ShapeNamePathAry").cloned())? else { return None };
        let mut shapes = Vec::new();
        // A body and its sensor often share one shape: keep it once.
        for p in &paths {
            if let Some(Byml::String(f)) = p.get("FilePath") {
                for s in pack.doc(&file(f)).map(|d| shape_param(&d)).unwrap_or_default() {
                    if !shapes.contains(&s) {
                        shapes.push(s);
                    }
                }
            }
        }
        Some(shapes)
    })()
    .unwrap_or_default();
    Some(Primitive { model, shapes })
}

fn vec3(v: Option<&Byml>) -> Option<Vec3> {
    let v = v?;
    let f = |k: &str| match v.get(k)? {
        Byml::F32(x) => Some(*x),
        _ => None,
    };
    Some([f("X")?, f("Y")?, f("Z")?])
}

fn f32_of(v: Option<&Byml>) -> Option<f32> {
    match v? {
        Byml::F32(x) => Some(*x),
        _ => None,
    }
}

/// The shapes of a Phive ShapeParam. Fields a shape leaves out come from the parameter's AutoCalc bounds.
fn shape_param(d: &Byml) -> Vec<Shape> {
    let auto = d.get("AutoCalc");
    let (min, max) = (vec3(auto.and_then(|a| a.get("Min"))), vec3(auto.and_then(|a| a.get("Max"))));
    let bounds = min.zip(max);
    let mid = |(a, b): (Vec3, Vec3)| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
    let half_x = |(a, b): (Vec3, Vec3)| (b[0] - a[0]) / 2.0;
    let mut out = Vec::new();
    let entries = |k: &str| d.get(k).and_then(Byml::as_array).map(|a| a.to_vec()).unwrap_or_default();
    for e in entries("Box") {
        let (lo, hi) = match (vec3(e.get("Center")), vec3(e.get("HalfExtents"))) {
            (Some(c), Some(h)) => ([c[0] - h[0], c[1] - h[1], c[2] - h[2]], [c[0] + h[0], c[1] + h[1], c[2] + h[2]]),
            _ => match bounds {
                Some(b) => b,
                None => continue,
            },
        };
        out.push(Shape::Box { min: lo, max: hi });
    }
    for e in entries("Sphere") {
        let center = vec3(e.get("Center")).or(bounds.map(mid));
        let radius = f32_of(e.get("Radius")).or(bounds.map(half_x));
        if let (Some(center), Some(radius)) = (center, radius) {
            out.push(Shape::Sphere { center, radius });
        }
    }
    for (k, capsule) in [("Cylinder", false), ("Capsule", true)] {
        for e in entries(k) {
            let ends = vec3(e.get("CenterA")).zip(vec3(e.get("CenterB"))).or(bounds.map(|(lo, hi)| {
                let c = mid((lo, hi));
                ([c[0], lo[1], c[2]], [c[0], hi[1], c[2]])
            }));
            let radius = f32_of(e.get("Radius")).or(bounds.map(half_x));
            if let (Some((a, b)), Some(radius)) = (ends, radius) {
                out.push(if capsule { Shape::Capsule { a, b, radius } } else { Shape::Cylinder { a, b, radius } });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Primitive models and shapes of a few actor types, read from the game's packs (the RomFS of the dump NXPORT_TEST_GAME_DIR
    /// names). Skipped without game data.
    #[test]
    fn primitives_from_packs_when_present() {
        let Some(romfs) = crate::editor::test_romfs() else { return };
        let files = |rel: &str| std::fs::read(format!("{romfs}/{rel}")).ok();
        let p = read("NavMeshCutBoxArea", &files).expect("a primitive model");
        assert_eq!(p.model, "NavMeshCutBoxArea");
        assert_eq!(p.shapes, vec![Shape::Box { min: [-0.5; 3], max: [0.5; 3] }]);
        let p = read("NavMeshCutCylinderArea", &files).expect("a primitive model");
        assert_eq!(p.shapes, vec![Shape::Cylinder { a: [0.0, 2.0, 0.0], b: [0.0; 3], radius: 1.0 }]);
        // Through the $parent chain.
        let p = read("ForbidAutoPlacementAreaOnlySphere", &files).expect("an inherited primitive model");
        assert_eq!(p.model, "ForbidAutoPlacementArea_Sphere");
        assert!(matches!(p.shapes.as_slice(), [Shape::Sphere { .. }]), "{:?}", p.shapes);
        // Not one the editor showed as a primitive.
        assert!(read("Area", &files).is_none());
        for name in ["Anchor_Sphere", "LowGravityAreaBox", "Miasma_Sphere_5", "HawkSafeArea"] {
            eprintln!("[primitive] {name}: {:?}", read(name, &files));
        }
    }
}
