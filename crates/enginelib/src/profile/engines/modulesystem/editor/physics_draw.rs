// The collision viewer: the bodies of Phive's worlds near the camera as wireframes, run by the world layer's
// gsys::ModelScene::drawDebug next to debug_draw's drawer. Each body's shape is drawn as the triangles Havok builds for
// it, in the colour Phive's config gives its collision layer. Bodies (world 0) are shown, sensors (world 1) are not,
// until the editor says otherwise; layers can be hidden one by one.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use crate::profile::engines::modulesystem::editor::debug_draw;
use crate::profile::libs::agl_dev_tools::DevTools;
use crate::profile::libs::hknp_shape::{HknpShape, SurfaceGeometry};
use crate::profile::libs::phive_config::{Layer, Layers};
use crate::profile::libs::phive_system::{PhiveSystem, WORLDS};

type Vec3 = [f32; 3];

/// Lines one pixel wide.
const LINE_WIDTH: f32 = 1.0;

/// How far from the camera collision is drawn at first (the editor's window changes it, up to debug_draw's distance):
/// every edge is a line of agl's immediate drawing, so it covers the camera's surroundings only.
const DEFAULT_DISTANCE: f32 = 25.0;

static SHOW: AtomicBool = AtomicBool::new(false);
/// How far from the camera collision is drawn (f32 bits).
static DISTANCE: AtomicU32 = AtomicU32::new(DEFAULT_DISTANCE.to_bits());
/// Which worlds are shown: the bodies, not the sensors.
static WORLD_SHOWN: [AtomicBool; WORLDS] = [AtomicBool::new(true), AtomicBool::new(false)];
/// Hidden layers (world, layer).
static HIDDEN: Mutex<BTreeSet<(usize, u32)>> = Mutex::new(BTreeSet::new());
/// Where the camera was when last drawn.
static EYE: Mutex<Option<Vec3>> = Mutex::new(None);
/// What to draw: lines in the world and their colour, made between frames.
static LINES: Mutex<Vec<(Vec3, Vec3, [f32; 4])>> = Mutex::new(Vec::new());
/// Each world's layers (names, colours) and how many of its bodies are in each.
static LAYERS: Mutex<[Vec<(Layer, usize)>; WORLDS]> = Mutex::new([Vec::new(), Vec::new()]);

/// A shape's surface: its vertices, the edges of its triangles (each once) and the sphere around it, in the shape's
/// space.
struct Surface {
    vertices: Vec<Vec3>,
    edges: Vec<[u32; 2]>,
    center: Vec3,
    radius: f32,
}

/// Surfaces built, by shape; only the game's main thread touches them.
static SURFACES: Mutex<Option<HashMap<HknpShape, Arc<Surface>>>> = Mutex::new(None);

/// Adds the drawer to the model scenes' debug drawing.
pub fn install(addrs: At) {
    AT.give(addrs);
    crate::profile::libs::gsys::add_debug_drawer(crate::profile::libs::gsys::Drawer { wants, draw });
}

/// Whether collision is drawn.
pub fn shown() -> bool {
    SHOW.load(Ordering::Relaxed)
}

pub fn show(on: bool) {
    if on && !SHOW.swap(true, Ordering::Relaxed) {
        static STARTED: AtomicBool = AtomicBool::new(false);
        if !STARTED.swap(true, Ordering::Relaxed) {
            crate::profile::game_thread::between_frames(refresh);
        }
    }
    SHOW.store(on, Ordering::Relaxed);
}

/// How far from the camera collision is drawn, and the farthest it can be.
pub fn distance() -> (f32, f32) {
    (f32::from_bits(DISTANCE.load(Ordering::Relaxed)), debug_draw::DRAW_DISTANCE)
}

pub fn set_distance(d: f32) {
    DISTANCE.store(d.clamp(0.0, debug_draw::DRAW_DISTANCE).to_bits(), Ordering::Relaxed);
}

pub fn world_shown(world: usize) -> bool {
    WORLD_SHOWN.get(world).is_some_and(|w| w.load(Ordering::Relaxed))
}

pub fn show_world(world: usize, on: bool) {
    if let Some(w) = WORLD_SHOWN.get(world) {
        w.store(on, Ordering::Relaxed);
    }
}

/// A world's layers: name, colour, bodies in it, and whether it is hidden.
pub fn layers(world: usize) -> Vec<(String, [f32; 4], usize, bool)> {
    let hidden = HIDDEN.lock().unwrap();
    LAYERS.lock().unwrap().get(world).map_or(Vec::new(), |l| {
        l.iter().enumerate().map(|(i, (layer, n))| (layer.name.clone(), layer.color, *n, hidden.contains(&(world, i as u32)))).collect()
    })
}

pub fn set_layer_hidden(world: usize, layer: u32, hide: bool) {
    let mut hidden = HIDDEN.lock().unwrap();
    if hide {
        hidden.insert((world, layer));
    } else {
        hidden.remove(&(world, layer));
    }
}

/// Between two frames, while shown: the lines of the bodies near the camera, from the shown worlds and layers.
fn refresh() {
    if !SHOW.load(Ordering::Relaxed) {
        return;
    }
    let (Some(at), Some(system)) = (AT.get(), PhiveSystem::instance()) else { return };
    let Some(eye) = *EYE.lock().unwrap() else { return };
    let distance = distance().0;
    let config = system.config();
    let framework = system.dynamics_framework();
    let hidden = HIDDEN.lock().unwrap().clone();
    let mut surfaces = SURFACES.lock().unwrap();
    let surfaces = surfaces.get_or_insert_with(HashMap::new);
    let mut seen = BTreeSet::new();
    let mut lines = Vec::new();
    let mut layers: [Vec<(Layer, usize)>; WORLDS] = [Vec::new(), Vec::new()];
    for (world, table) in [(0, Layers::Entity), (1, Layers::Sensor)] {
        layers[world] = config.map(|c| c.layers(table)).unwrap_or_default().into_iter().map(|l| (l, 0)).collect();
        let Some(hknp) = framework.and_then(|f| f.world(world)).and_then(|w| w.hknp_world()) else { continue };
        for body in hknp.bodies() {
            let Some(layer) = body.rigid_body().and_then(|r| r.layer(world)) else { continue };
            if let Some(l) = layers[world].get_mut(layer as usize) {
                l.1 += 1;
            }
            if !world_shown(world) || hidden.contains(&(world, layer)) {
                continue;
            }
            let (Some(shape), Some((rot, pos))) = (body.shape(), body.transform()) else { continue };
            seen.insert(shape.0);
            let surface = surfaces.entry(shape).or_insert_with(|| Arc::new(surface(shape, at.level_of_detail))).clone();
            let to_world = |p: Vec3| -> Vec3 { std::array::from_fn(|r| (0..3).map(|c| rot[r * 3 + c] * p[c]).sum::<f32>() + pos[r]) };
            if far(to_world(surface.center), eye, distance + surface.radius) {
                continue;
            }
            let color = layers[world].get(layer as usize).map_or([0.0, 0.0, 0.0, 1.0], |l| l.0.color);
            let points: Vec<Vec3> = surface.vertices.iter().map(|&p| to_world(p)).collect();
            for &[a, b] in &surface.edges {
                let (a, b) = (points[a as usize], points[b as usize]);
                if !(far(a, eye, distance) && far(b, eye, distance)) {
                    lines.push((a, b, color));
                }
            }
        }
    }
    surfaces.retain(|s, _| seen.contains(&s.0));
    *LAYERS.lock().unwrap() = layers;
    // Swapped, so the old list is freed after the lock: drawing waits on it.
    let _old = std::mem::replace(&mut *LINES.lock().unwrap(), lines);
}

/// A shape's surface as Havok builds it, and the sphere around it.
fn surface(shape: HknpShape, level_of_detail: u32) -> Surface {
    let SurfaceGeometry { vertices, triangles } = shape.build_surface_geometry(level_of_detail).unwrap_or_default();
    let mut edges: Vec<[u32; 2]> = triangles.iter().flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]]).map(|[a, b]| [a.min(b), a.max(b)]).collect();
    edges.sort_unstable();
    edges.dedup();
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &vertices {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    if vertices.is_empty() {
        return Surface { vertices, edges, center: [0.0; 3], radius: 0.0 };
    }
    let center: Vec3 = std::array::from_fn(|k| (min[k] + max[k]) * 0.5);
    let radius = vertices.iter().map(|p| dist2(*p, center)).fold(0.0f32, f32::max).sqrt();
    Surface { vertices, edges, center, radius }
}

fn dist2(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

fn far(p: Vec3, eye: Vec3, distance: f32) -> bool {
    !(dist2(p, eye) <= distance * distance)
}

/// Whether there is something to draw in the layer named `layer`: in the world's, while collision is shown.
fn wants(layer: &str) -> bool {
    SHOW.load(Ordering::Relaxed) && debug_draw::is_world_layer(layer)
}

unsafe fn draw(d: &crate::profile::libs::gsys::DebugDraw) {
    let Some((view, projection, eye)) = debug_draw::view(d) else { return };
    *EYE.lock().unwrap() = Some(eye);
    let lines = LINES.lock().unwrap();
    if lines.is_empty() || !DevTools::apply_line_state(d.ctx, false) || !DevTools::begin_draw_imm(d.ctx, view, projection) {
        return;
    }
    for (a, b, color) in lines.iter() {
        DevTools::draw_line_imm(d.ctx, a, b, color, LINE_WIDTH);
    }
}

/// What a version builds surfaces with.
pub struct At {
    /// The level of detail Phive's draw-shape thread builds surfaces at.
    pub level_of_detail: u32,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
