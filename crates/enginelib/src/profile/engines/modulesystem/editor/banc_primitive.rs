// The map editor's primitive models. An actor type the editor showed as a primitive (areas, anchors, navigation-mesh
// cutters: things with no model of their own) names one in its actor parameters (Components.BancPrimitiveModelComponentRef,
// directly or through its $parent chain). The component files themselves stay with the editor; the shape and size come
// from the actor's own physics shape (Phive ShapeParam), in the actor's local space before its placement scale.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::profile::engines::modulesystem::editor::actor_pack::ActorPack;
use crate::profile::engines::modulesystem::editor::byml::Byml;

pub type Vec3 = [f32; 3];

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Box { min: Vec3, max: Vec3 },
    Sphere { center: Vec3, radius: f32 },
    /// A cylinder between the centres of its two ends.
    Cylinder { a: Vec3, b: Vec3, radius: f32 },
    /// A capsule between the centres of its two half-spheres.
    Capsule { a: Vec3, b: Vec3, radius: f32 },
    /// A cone: the disc of `radius` around `base`, narrowing to `apex`.
    Cone { base: Vec3, apex: Vec3, radius: f32 },
    /// The half of a sphere on the side of `up`.
    Hemisphere { center: Vec3, up: Vec3, radius: f32 },
}

/// An actor type's primitive model: the model the editor named and the physics shape it stands for.
#[derive(Debug)]
pub struct Primitive {
    pub model: String,
    pub shapes: Vec<Shape>,
    /// Where the shapes are given in the actor's own space before its placement scale: none. Where a version sizes them
    /// from the placement scale itself: (the placement scale and this factor -> the shapes in the unscaled space, factor).
    pub sized: Option<(fn(Vec3, f32) -> Vec<Shape>, f32)>,
}

/// A version's own stand-in shapes for actor types (in place of the primitive models named in actor parameters): the
/// actor type's name -> its primitive.
pub static STAND_IN: crate::profile::given::Given<fn(&str) -> Option<Primitive>> = crate::profile::given::Given::new();

/// The actor parameters' key naming the editor's primitive model.
const PRIMITIVE_KEY: &str = "BancPrimitiveModelComponentRef";

static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Primitive>>>>> = OnceLock::new();

/// The primitive model of actor type `name`, None if the editor showed it some other way (or its pack is unreadable).
/// Loads the actor's pack the first time: on the game's main thread.
pub fn lookup(name: &str) -> Option<Arc<Primitive>> {
    let cache = CACHE.get_or_init(Default::default);
    if let Some(p) = cache.lock().unwrap().get(name) {
        return p.clone();
    }
    let p = match STAND_IN.get() {
        Some(f) => f(name),
        None => read(name),
    }
    .map(Arc::new);
    cache.lock().unwrap().insert(name.to_string(), p.clone());
    p
}

/// Whether `name` was looked up already (lookup then costs nothing).
pub fn known(name: &str) -> bool {
    CACHE.get().is_some_and(|c| c.lock().unwrap().contains_key(name))
}

/// An actor type's primitive model from its pack.
fn read(name: &str) -> Option<Primitive> {
    let pack = ActorPack::open(name)?;
    let component = |k: &'static str| move |d: &Byml| d.get("Components").and_then(|c| c.get(k)).cloned();
    let named = match pack.inherited(&pack.actor(), &component(PRIMITIVE_KEY)) {
        Some(Byml::String(model)) => Some(model.rsplit('/').next().unwrap_or(&model).split('.').next().unwrap_or_default().to_string()),
        _ => None,
    };
    // An actor with no model at all (its ModelInfo is None) stands for its physics shape, as an area does.
    let modelless = matches!(pack.inherited(&pack.actor(), &component("ModelInfoRef")), Some(Byml::String(m)) if m.rsplit('/').next().is_some_and(|n| n.starts_with("None.")));
    if named.is_none() && !modelless {
        return None;
    }
    let model = named.clone().unwrap_or_default();
    let shapes = (|| {
        let Byml::String(physics) = pack.inherited(&pack.actor(), &component("PhysicsRef"))? else { return None };
        let Byml::String(set) = pack.inherited(&physics, &|d| d.get("ControllerSetPath").cloned())? else { return None };
        let Byml::Array(paths) = pack.inherited(&set, &|d| d.get("ShapeNamePathAry").cloned())? else { return None };
        let mut shapes = Vec::new();
        // A body and its sensor often share one shape: keep it once.
        for p in &paths {
            if let Some(Byml::String(f)) = p.get("FilePath") {
                for s in pack.doc(&pack.path(f)).map(|d| shape_param(&d)).unwrap_or_default() {
                    if !shapes.contains(&s) {
                        shapes.push(s);
                    }
                }
            }
        }
        Some(shapes)
    })()
    .unwrap_or_default();
    // A model-less actor is shown only where its shape is known.
    if named.is_none() && shapes.is_empty() {
        return None;
    }
    Some(Primitive { model, shapes, sized: None })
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
