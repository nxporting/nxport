// The map editor's primitive models. An actor type the editor showed as a primitive (areas, anchors, navigation-mesh
// cutters: things with no model of their own) names one in its actor parameters (Components.BancPrimitiveModelComponentRef,
// directly or through its $parent chain). The component files themselves stay with the editor; the shape and size come
// from the actor's own physics shape (Phive ShapeParam), in the actor's local space before its placement scale.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::profile::engines::modulesystem::engine::actor::actor_pack::ActorPack;
use crate::profile::libs::byaml::byml::Byml;

pub use crate::profile::libs::sead::vector::Vec3;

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
    /// Where the placement picks the shape (the blackboard's RigidBodyShapeType, the actor's own value or this default
    /// the type declares) and sizes it by its scale: an area whose shape param is the unit box and nothing more.
    pub typed: Option<i32>,
    /// Shapes in metres whatever the placement's scale: what the type's light or sound parameters describe (a point
    /// light's source, a sound's distances). Drawn instead of `shapes`, from the actor's own origin.
    pub fixed: Vec<Shape>,
}

/// The blackboard parameter that picks an area's shape.
pub const SHAPE_TYPE_KEY: &std::ffi::CStr = c"RigidBodyShapeType";

impl Primitive {
    /// The shapes to draw for a placement of scale `scale` whose blackboard says `shape_type`, in the space of its
    /// rotation and position, and the scale that space is drawn with (the placement's, unless the shapes are sized by it).
    pub fn placed(&self, scale: Vec3, shape_type: Option<i32>) -> (Vec<Shape>, Vec3) {
        if !self.fixed.is_empty() {
            return (self.fixed.clone(), [1.0; 3]);
        }
        if let Some(default) = self.typed {
            return (typed_shapes(shape_type.unwrap_or(default), scale), [1.0; 3]);
        }
        match self.sized {
            Some((f, k)) => (f(scale, k), [1.0; 3]),
            None => (self.shapes.clone(), scale),
        }
    }
}

/// The volume of an area of RigidBodyShapeType `shape_type` (the area renderer's table, main+0x3814a5c in TotK 1.1.2, sorts
/// the values 0 and 4 as spheres, 1 a box, 3 a cylinder, 5 a capsule; 2 has a kind of its own, not drawn) at scale `s`, as
/// the game's sensor body has it: the shape stands on the actor's origin, the scale's x and z are half widths (a sphere's,
/// cylinder's and capsule's radius is x) and the height is twice the scale's y.
fn typed_shapes(shape_type: i32, s: Vec3) -> Vec<Shape> {
    let (r, h) = (s[0], 2.0 * s[1]);
    match shape_type {
        0 | 4 => vec![Shape::Sphere { center: [0.0, s[1], 0.0], radius: r }],
        1 => vec![Shape::Box { min: [-s[0], 0.0, -s[2]], max: [s[0], h, s[2]] }],
        3 => vec![Shape::Cylinder { a: [0.0; 3], b: [0.0, h, 0.0], radius: r }],
        5 => vec![Shape::Capsule { a: [0.0, r.min(s[1]), 0.0], b: [0.0, (h - r).max(s[1]), 0.0], radius: r }],
        _ => Vec::new(),
    }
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
    let fixed = light_shapes(&pack).or_else(|| spot_bgm_shapes(&pack)).unwrap_or_default();
    let typed = shape_type_default(&pack);
    if named.is_none() && !modelless && fixed.is_empty() && typed.is_none() {
        return None;
    }
    // Only a model-less actor stands for its physics shape.
    let stands_for_physics = named.is_some() || modelless;
    let model = named.clone().unwrap_or_default();
    let shapes = (|| {
        stands_for_physics.then_some(())?;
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
    if named.is_none() && shapes.is_empty() && typed.is_none() && fixed.is_empty() {
        return None;
    }
    Some(Primitive { model, shapes, sized: None, typed, fixed })
}

/// A parameter file's value of `key` along its $parent chain.
fn value_of(pack: &ActorPack, reference: &str, key: &str) -> Option<Byml> {
    pack.inherited(reference, &|d| d.get(key).cloned())
}

/// The light a type's PointLightParam describes, as shapes at the actor's origin plus the light's own offset: a point
/// light's source sphere (LightSourceRadius).
fn light_shapes(pack: &ActorPack) -> Option<Vec<Shape>> {
    let Byml::String(light) = pack.inherited(&pack.actor(), &|d| d.get("Components").and_then(|c| c.get("PointLightRef")).cloned())? else { return None };
    let Byml::Array(objects) = value_of(pack, &light, "Object")? else { return None };
    let Some(Byml::String(object)) = objects.first() else { return None };
    let num = |k: &str| f32_of(value_of(pack, object, k).as_ref());
    let offset = vec3(value_of(pack, object, "PosOffset").as_ref()).unwrap_or([0.0; 3]);
    let kind = match value_of(pack, object, "LightType") {
        Some(Byml::String(k)) => k,
        _ => String::new(),
    };
    match kind.as_str() {
        // The dark-reveal volumes are sized by the placement; a spot light's cone is not drawn (how the game turns
        // SpotLightAngle into the cone is not read).
        "SpotLight" | "DarkRevealBox" | "DarkRevealSphere" => None,
        _ => num("LightSourceRadius").map(|radius| vec![Shape::Sphere { center: offset, radius }]),
    }
}

/// A spot BGM's distances (SpotBgmAttenuation: where it is at full volume, where it starts fading out, where it ends) as
/// spheres around the actor, through its GameParameterTable's SpotBgmParam and the curve that names.
fn spot_bgm_shapes(pack: &ActorPack) -> Option<Vec<Shape>> {
    let Byml::String(table) = pack.inherited(&pack.actor(), &|d| d.get("Components").and_then(|c| c.get("GameParameterTableRef")).cloned())? else { return None };
    let Byml::String(param) = pack.inherited(&table, &|d| d.get("Components").and_then(|c| c.get("SpotBgmParam")).cloned())? else { return None };
    let Byml::String(curve) = value_of(pack, &param, "CurveName")? else { return None };
    let spheres: Vec<Shape> = ["StartDistance", "ExtinctionStartDistance", "MaxDistance"]
        .iter()
        .filter_map(|k| f32_of(value_of(pack, &curve, k).as_ref()))
        .filter(|&r| r > 0.0)
        .map(|radius| Shape::Sphere { center: [0.0; 3], radius })
        .collect();
    (!spheres.is_empty()).then_some(spheres)
}

/// The default of the type's RigidBodyShapeType parameter, where its blackboard declares one.
fn shape_type_default(pack: &ActorPack) -> Option<i32> {
    let Byml::String(info) = pack.inherited(&pack.actor(), &|d| d.get("Components").and_then(|c| c.get("BlackboardRef")).cloned())? else { return None };
    let Byml::Array(tables) = pack.inherited(&info, &|d| d.get("BlackboardParamTables").cloned())? else { return None };
    tables.iter().find_map(|t| {
        let Byml::String(t) = t else { return None };
        let Byml::Array(params) = pack.inherited(t, &|d| d.get("BlackboardParamS32Array").cloned())? else { return None };
        params.iter().find_map(|p| match (p.get("BBKey")?, p.get("InitVal")?) {
            (Byml::String(k), Byml::I32(v)) if k.as_bytes() == SHAPE_TYPE_KEY.to_bytes() => Some(*v),
            _ => None,
        })
    })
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
