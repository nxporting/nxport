// The nav mesh viewer: the faces of the AI world's loaded nav mesh sections as their edges, drawn by the world layer's
// gsys::ModelScene::drawDebug next to the collision viewer. Faces take the colour Phive's config gives their nav mesh
// material. Each section's edges are made once, when the section appears or moves, into a retained mesh per material
// (physics_draw's line sets) and drawn when in view. The mesh lies in the ground it was built from, so its lines are
// drawn over the scene.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use crate::profile::engines::modulesystem::editor::debug_draw;
use crate::profile::engines::modulesystem::editor::physics_draw::{self, LineSet};
use crate::profile::libs::hkai_world::HkaiWorld;
use crate::profile::libs::phive_config::{Layer, Layers};
use crate::profile::libs::phive_system::PhiveSystem;

type Vec3 = [f32; 3];

static SHOW: AtomicBool = AtomicBool::new(false);
/// The materials (names, colours) and how many faces are in each; the sections loaded.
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

/// The sections loaded; the materials: name, colour and how many of the drawn faces are in it.
pub fn stats() -> (u32, Vec<(String, [f32; 4], usize)>) {
    let materials = MATERIALS.lock().unwrap().iter().map(|(l, n)| (l.name.clone(), l.color, *n)).collect();
    (SECTIONS.load(Ordering::Relaxed), materials)
}

/// What a section's retained meshes were made from: where it is (its index, instance and placement) and how many faces
/// of each material it had.
struct Made {
    stamp: u64,
    counts: Vec<usize>,
}

static MADE: Mutex<Option<HashMap<u32, Made>>> = Mutex::new(None);

/// The mesh id of a section's faces of one material.
fn mesh_id(section: u32, material: usize) -> u64 {
    (u64::from(section) << 32) | material as u64
}

/// Between two frames, while shown: the sections not yet made (or moved) are made into meshes, those gone freed.
fn refresh() {
    if !SHOW.load(Ordering::Relaxed) {
        return;
    }
    let (Some(at), Some(world)) = (AT.get(), HkaiWorld::instance()) else { return };
    let mut materials: Vec<(Layer, usize)> =
        PhiveSystem::instance().and_then(|s| s.config()).map(|c| c.layers(Layers::NavMeshMaterial)).unwrap_or_default().into_iter().map(|l| (l, 0)).collect();
    let sections = world.sections();
    let mut made_guard = MADE.lock().unwrap();
    let made = made_guard.get_or_insert_with(HashMap::new);
    let mut sets = Vec::new();
    let mut keep = HashSet::new();
    let mut present = HashSet::new();
    for (index, instance) in &sections {
        let Some((rot, pos)) = instance.transform() else { continue };
        let bounds = instance.bounds();
        let stamp = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (instance.0, materials.len()).hash(&mut h);
            rot.map(f32::to_bits).hash(&mut h);
            pos.map(f32::to_bits).hash(&mut h);
            bounds.map(|(a, b)| (a.map(f32::to_bits), b.map(f32::to_bits))).hash(&mut h);
            h.finish()
        };
        present.insert(*index);
        if let Some(m) = made.get(index).filter(|m| m.stamp == stamp) {
            for (id, n) in m.counts.iter().enumerate() {
                keep.insert(mesh_id(*index, id));
                if let Some(slot) = materials.get_mut(id) {
                    slot.1 += n;
                }
            }
            continue;
        }
        let to_world = |p: Vec3| -> Vec3 { std::array::from_fn(|r| (0..3).map(|c| rot[r * 3 + c] * p[c]).sum::<f32>() + pos[r]) };
        let Some(mesh) = instance.nav_mesh() else { continue };
        let points: Vec<Vec3> = mesh.vertices.iter().map(|&p| to_world(p)).collect();
        let origin = bounds.map_or_else(|| points.first().copied().unwrap_or([0.0; 3]), |(min, max)| to_world(std::array::from_fn(|k| (min[k] + max[k]) * 0.5)));
        // Edges by material (one more for faces of none), each edge once in the section.
        let mut by: Vec<(Vec<Vec3>, Vec<[u32; 2]>)> = (0..=materials.len()).map(|_| (Vec::new(), Vec::new())).collect();
        let mut counts = vec![0usize; materials.len() + 1];
        let mut drawn: HashSet<(i32, i32)> = HashSet::new();
        for face in &mesh.faces {
            let edges = (face.start_edge.max(0) as usize..).take(face.num_edges.max(0) as usize).filter_map(|e| mesh.edges.get(e).copied().flatten());
            let edges: Vec<_> = edges.filter(|e| points.get(e.a as usize).is_some() && points.get(e.b as usize).is_some()).collect();
            // As the game's query: past the last material reads as material 0.
            let material = face.data.map(|d| (d >> at.material_shift) as usize).map(|m| if m <= at.material_max as usize { m } else { 0 });
            let slot = material.filter(|&m| m < materials.len()).unwrap_or(materials.len());
            counts[slot] += 1;
            let (vertices, lines) = &mut by[slot];
            for e in edges {
                if drawn.insert((e.a.min(e.b), e.a.max(e.b))) {
                    let mut point = |p: Vec3| {
                        vertices.push(std::array::from_fn(|k| p[k] - origin[k]));
                        (vertices.len() - 1) as u32
                    };
                    let (a, b) = (point(points[e.a as usize]), point(points[e.b as usize]));
                    lines.push([a, b]);
                }
            }
        }
        for (slot, (vertices, edges)) in by.into_iter().enumerate() {
            let color = materials.get(slot).map_or([0.0, 0.0, 0.0, 1.0], |m| m.0.color);
            if let Some(m) = materials.get_mut(slot) {
                m.1 += counts[slot];
            }
            if !edges.is_empty() {
                sets.push((mesh_id(*index, slot), LineSet { origin, vertices, edges }, color));
                keep.insert(mesh_id(*index, slot));
            }
        }
        made.insert(*index, Made { stamp, counts });
    }
    made.retain(|k, _| present.contains(k));
    drop(made_guard);
    SECTIONS.store(sections.len() as u32, Ordering::Relaxed);
    *MATERIALS.lock().unwrap() = materials;
    physics_draw::retain_line_sets(OWNER, sets, &keep);
}

/// The owner of nav mesh sets among physics_draw's retained lines.
const OWNER: u8 = 1;

/// Whether there is something to draw in the layer named `layer`: in the world's, while the nav mesh is shown.
fn wants(layer: &str) -> bool {
    SHOW.load(Ordering::Relaxed) && debug_draw::is_world_layer(layer)
}

unsafe fn draw(d: &crate::profile::libs::gsys::DebugDraw) {
    let Some((view, projection, _)) = debug_draw::view(d) else { return };
    // Depth-tested, as the collision lines: hidden behind what stands in front of it.
    physics_draw::draw_line_sets(d.ctx, OWNER, |_| true, false, view, projection);
}

/// How a version keeps a face's material in its face data.
pub struct At {
    /// The material's bits (above this shift) and its largest value.
    pub material_shift: u32,
    pub material_max: u32,
}

pub static AT: crate::profile::given::Given<At> = crate::profile::given::Given::new();
