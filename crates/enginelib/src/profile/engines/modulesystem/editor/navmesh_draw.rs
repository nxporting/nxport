// The nav mesh viewer: the faces of the AI world's loaded nav mesh sections near the camera, as their edges, drawn by
// the world layer's gsys::ModelScene::drawDebug next to the collision viewer. Faces take the colour Phive's config gives
// their nav mesh material; edges on a mesh's boundary (no face across them) are drawn wider. The mesh lies in the ground
// it was built from, so its lines are drawn over the scene.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use crate::profile::engines::modulesystem::editor::debug_draw;
use crate::profile::libs::agl_dev_tools::DevTools;
use crate::profile::libs::hkai_world::HkaiWorld;
use crate::profile::libs::phive_config::{Layer, Layers};
use crate::profile::libs::phive_system::PhiveSystem;

type Vec3 = [f32; 3];

const LINE_WIDTH: f32 = 1.0;
const BOUNDARY_WIDTH: f32 = 2.0;

/// How far from the camera faces are drawn at first (the Navmesh window changes it, up to debug_draw's distance): every
/// edge is a line of agl's immediate drawing, so it covers the camera's surroundings only.
const DEFAULT_DISTANCE: f32 = 30.0;

static SHOW: AtomicBool = AtomicBool::new(false);
/// How far from the camera faces are drawn (f32 bits).
static DISTANCE: AtomicU32 = AtomicU32::new(DEFAULT_DISTANCE.to_bits());
/// Where the camera was when last drawn.
static EYE: Mutex<Option<Vec3>> = Mutex::new(None);
/// What to draw: lines in the world, their colour and width, made between frames.
static LINES: Mutex<Vec<(Vec3, Vec3, [f32; 4], f32)>> = Mutex::new(Vec::new());
/// The materials (names, colours) and how many drawn faces are in each; the sections loaded.
static MATERIALS: Mutex<Vec<(Layer, usize)>> = Mutex::new(Vec::new());
static SECTIONS: AtomicU32 = AtomicU32::new(0);

/// Adds the drawer to the model scenes' debug drawing.
pub fn install(addrs: At) {
    AT.give(addrs);
    crate::profile::libs::gsys::add_debug_drawer(crate::profile::libs::gsys::Drawer { wants, draw });
}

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

/// How far from the camera faces are drawn, and the farthest it can be.
pub fn distance() -> (f32, f32) {
    (f32::from_bits(DISTANCE.load(Ordering::Relaxed)), debug_draw::DRAW_DISTANCE)
}

pub fn set_distance(d: f32) {
    DISTANCE.store(d.clamp(0.0, debug_draw::DRAW_DISTANCE).to_bits(), Ordering::Relaxed);
}

/// The sections loaded; the materials: name, colour and how many of the drawn faces are in it.
pub fn stats() -> (u32, Vec<(String, [f32; 4], usize)>) {
    let materials = MATERIALS.lock().unwrap().iter().map(|(l, n)| (l.name.clone(), l.color, *n)).collect();
    (SECTIONS.load(Ordering::Relaxed), materials)
}

/// Between two frames, while shown: the edges of the faces near the camera.
fn refresh() {
    if !SHOW.load(Ordering::Relaxed) {
        return;
    }
    let (Some(at), Some(world)) = (AT.get(), HkaiWorld::instance()) else { return };
    let Some(eye) = *EYE.lock().unwrap() else { return };
    let distance = distance().0;
    let mut materials: Vec<(Layer, usize)> =
        PhiveSystem::instance().and_then(|s| s.config()).map(|c| c.layers(Layers::NavMeshMaterial)).unwrap_or_default().into_iter().map(|l| (l, 0)).collect();
    let sections = world.sections();
    let mut lines = Vec::new();
    for (_, instance) in &sections {
        let Some((rot, pos)) = instance.transform() else { continue };
        let to_world = |p: Vec3| -> Vec3 { std::array::from_fn(|r| (0..3).map(|c| rot[r * 3 + c] * p[c]).sum::<f32>() + pos[r]) };
        if let Some((min, max)) = instance.bounds() {
            let center: Vec3 = to_world(std::array::from_fn(|k| (min[k] + max[k]) * 0.5));
            let radius = dist2(min, max).sqrt() * 0.5;
            if far(center, eye, distance + radius) {
                continue;
            }
        }
        let Some(mesh) = instance.nav_mesh() else { continue };
        let points: Vec<Vec3> = mesh.vertices.iter().map(|&p| to_world(p)).collect();
        let mut drawn: HashSet<(i32, i32)> = HashSet::new();
        for face in &mesh.faces {
            let edges = (face.start_edge.max(0) as usize..).take(face.num_edges.max(0) as usize).filter_map(|e| mesh.edges.get(e).copied().flatten());
            let edges: Vec<_> = edges.filter(|e| points.get(e.a as usize).is_some() && points.get(e.b as usize).is_some()).collect();
            if edges.iter().all(|e| far(points[e.a as usize], eye, distance)) {
                continue;
            }
            let material = face.data.map(|d| (d >> at.material_shift) as usize).filter(|&m| m <= at.material_max as usize);
            let color = match material.and_then(|m| materials.get_mut(m)) {
                Some(m) => {
                    m.1 += 1;
                    m.0.color
                }
                None => [0.0, 0.0, 0.0, 1.0],
            };
            for e in edges {
                if drawn.insert((e.a.min(e.b), e.a.max(e.b))) {
                    let width = if e.opposite_face.is_none() { BOUNDARY_WIDTH } else { LINE_WIDTH };
                    lines.push((points[e.a as usize], points[e.b as usize], color, width));
                }
            }
        }
    }
    SECTIONS.store(sections.len() as u32, Ordering::Relaxed);
    *MATERIALS.lock().unwrap() = materials;
    // Swapped, so the old list is freed after the lock: drawing waits on it.
    let _old = std::mem::replace(&mut *LINES.lock().unwrap(), lines);
}

fn dist2(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

fn far(p: Vec3, eye: Vec3, distance: f32) -> bool {
    !(dist2(p, eye) <= distance * distance)
}

/// Whether there is something to draw in the layer named `layer`: in the world's, while the nav mesh is shown.
fn wants(layer: &str) -> bool {
    SHOW.load(Ordering::Relaxed) && debug_draw::is_world_layer(layer)
}

unsafe fn draw(d: &crate::profile::libs::gsys::DebugDraw) {
    let Some((view, projection, eye)) = debug_draw::view(d) else { return };
    *EYE.lock().unwrap() = Some(eye);
    let lines = LINES.lock().unwrap();
    if lines.is_empty() || !DevTools::apply_line_state(d.ctx, true) || !DevTools::begin_draw_imm(d.ctx, view, projection) {
        return;
    }
    for (a, b, color, width) in lines.iter() {
        DevTools::draw_line_imm(d.ctx, a, b, color, *width);
    }
}

/// How a version keeps a face's material in its face data.
pub struct At {
    /// The material's bits (above this shift) and its largest value.
    pub material_shift: u32,
    pub material_max: u32,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
