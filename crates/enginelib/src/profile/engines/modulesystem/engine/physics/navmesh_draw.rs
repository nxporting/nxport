// The nav mesh viewer: the faces of the AI world's loaded nav mesh sections as their edges, drawn by the world layer's
// gsys::ModelScene::drawDebug next to the collision viewer. Faces take the colour Phive's config gives their nav mesh
// material, or, seen as a kind of character, a colour for what the material is to it. Each section's edges are made once, when the section appears or moves, into a retained mesh per material
// (physics_draw's line sets) and drawn when in view. The mesh lies in the ground it was built from, so its lines are
// drawn over the scene.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use crate::profile::libs::gsys::model_scene::is_world_layer;
use crate::profile::engines::modulesystem::engine::physics::physics_draw::{self, LineSet};
use crate::profile::libs::hkai::world::HkaiWorld;
use crate::profile::libs::phive::config::{Layer, Layers, Passage};
use crate::profile::engines::modulesystem::scene::nav_mesh_mgr::{Files, NavMeshMgr};
use crate::profile::libs::phive::system::PhiveSystem;
use crate::profile::libs::sead::hostio::{Context, PropertyEvent, Reflexible};

use crate::profile::libs::sead::math::vector::Vec3;

static SHOW: AtomicBool = AtomicBool::new(false);
/// The materials (names, colours) and how many faces are in each; the sections loaded.
static MATERIALS: Mutex<Vec<(Layer, usize)>> = Mutex::new(Vec::new());
static SECTIONS: AtomicU32 = AtomicU32::new(0);
/// How many sections of each source are loaded (the game's NavMeshMgr known), and which sources are hidden.
static SOURCES: Mutex<Option<[usize; Source::ALL.len()]>> = Mutex::new(None);
static SOURCES_HIDDEN: AtomicU32 = AtomicU32::new(0);

/// Where a section comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// A tile of the field.
    Tile,
    /// The stage's one mesh.
    Stage,
    /// Made for an object.
    Object,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Tile, Source::Stage, Source::Object];
}

pub fn source_shown(source: Source) -> bool {
    SOURCES_HIDDEN.load(Ordering::Relaxed) >> source as u32 & 1 == 0
}

pub fn show_source(source: Source, on: bool) {
    let bit = 1 << source as u32;
    if on {
        SOURCES_HIDDEN.fetch_and(!bit, Ordering::Relaxed);
    } else {
        SOURCES_HIDDEN.fetch_or(bit, Ordering::Relaxed);
    }
}

/// How many sections of each source are loaded, where the version's NavMeshMgr is known.
pub fn sources() -> Option<[usize; Source::ALL.len()]> {
    *SOURCES.lock().unwrap()
}

/// The kind of character the mesh is seen as (its index in the config's table; `NO_CHARACTER`: by material).
static VIEW_AS: AtomicU32 = AtomicU32::new(NO_CHARACTER);
const NO_CHARACTER: u32 = u32::MAX;
/// What each material is to that kind of character (empty by material).
static PASSAGES: Mutex<Vec<Passage>> = Mutex::new(Vec::new());

/// The colour of a material by what it is to a kind of character.
pub fn passage_color(p: Passage) -> [f32; 4] {
    match p {
        Passage::Cost(c) if c > 1.0 => [0.95, 0.65, 0.1, 1.0],
        Passage::Cost(c) if c < 1.0 => [0.2, 0.8, 0.9, 1.0],
        Passage::Cost(_) => [0.3, 0.8, 0.35, 1.0],
        Passage::LeaveOnly => [0.75, 0.4, 0.95, 1.0],
        Passage::Closed => [0.95, 0.2, 0.2, 1.0],
    }
}

/// The kinds of character of the nav mesh.
pub fn characters() -> Vec<String> {
    let config = PhiveSystem::instance().and_then(|s| s.config());
    config.map(|c| c.layers(Layers::NavMeshCharacter)).unwrap_or_default().into_iter().map(|l| l.name).collect()
}

pub fn view_as() -> Option<usize> {
    Some(VIEW_AS.load(Ordering::Relaxed)).filter(|&v| v != NO_CHARACTER).map(|v| v as usize)
}

pub fn set_view_as(character: Option<usize>) {
    VIEW_AS.store(character.map_or(NO_CHARACTER, |c| c as u32), Ordering::Relaxed);
}

/// Adds the drawer to the model scenes' debug drawing.
pub fn install(addrs: At) {
    AT.give(addrs);
    crate::profile::libs::gsys::model_scene::add_debug_drawer(crate::profile::libs::gsys::model_scene::Drawer { wants, draw, last: false });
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

/// The sections loaded; the materials: name, the colour they are drawn in, how many of the drawn faces are in it and what
/// it is to the kind of character the mesh is seen as.
pub fn stats() -> (u32, Vec<(String, [f32; 4], usize, Option<Passage>)>) {
    let passages = PASSAGES.lock().unwrap().clone();
    let row = |(i, (l, n)): (usize, &(Layer, usize))| {
        let passage = passages.get(i).copied();
        (l.name.clone(), passage.map_or(l.color, passage_color), *n, passage)
    };
    let materials = MATERIALS.lock().unwrap().iter().enumerate().map(row).collect();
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
    let config = PhiveSystem::instance().and_then(|s| s.config());
    let mut materials: Vec<(Layer, usize)> = config.map(|c| c.layers(Layers::NavMeshMaterial)).unwrap_or_default().into_iter().map(|l| (l, 0)).collect();
    let character = view_as();
    let passages = config.zip(character).map(|(c, k)| c.passages(k)).unwrap_or_default();
    let sections = world.sections();
    let mut made_guard = MADE.lock().unwrap();
    let made = made_guard.get_or_insert_with(HashMap::new);
    let mut sets = Vec::new();
    let mut keep = HashSet::new();
    let mut present = HashSet::new();
    let files = NavMeshMgr::instance().and_then(|m| m.loaded());
    let mut counts_by_source = [0; Source::ALL.len()];
    for (index, instance) in &sections {
        if let Some((files, loaded)) = &files {
            let source = match files {
                _ if !loaded.contains(instance) => Source::Object,
                Files::Tiles => Source::Tile,
                Files::Stage => Source::Stage,
            };
            counts_by_source[source as usize] += 1;
            if !source_shown(source) {
                continue;
            }
        }
        let Some((rot, pos)) = instance.transform() else { continue };
        let bounds = instance.bounds();
        let stamp = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (instance.0, materials.len(), character).hash(&mut h);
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
            // Where the character cannot go, the face is crossed out from its corners to its middle.
            if passages.get(slot) == Some(&Passage::Closed) {
                let corners: Vec<Vec3> = edges.iter().map(|e| points[e.a as usize]).collect();
                let middle: Vec3 = std::array::from_fn(|k| corners.iter().map(|c| c[k]).sum::<f32>() / corners.len() as f32 - origin[k]);
                let center = vertices.len() as u32;
                vertices.push(middle);
                for c in &corners {
                    vertices.push(std::array::from_fn(|k| c[k] - origin[k]));
                    lines.push([center, vertices.len() as u32 - 1]);
                }
            }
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
            let color = passages.get(slot).map(|&p| passage_color(p)).or(materials.get(slot).map(|m| m.0.color)).unwrap_or([0.0, 0.0, 0.0, 1.0]);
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
    *SOURCES.lock().unwrap() = files.map(|_| counts_by_source);
    SECTIONS.store(sections.len() as u32, Ordering::Relaxed);
    *MATERIALS.lock().unwrap() = materials;
    *PASSAGES.lock().unwrap() = passages;
    physics_draw::retain_line_sets(OWNER, sets, &keep);
}

/// The owner of nav mesh sets among physics_draw's retained lines.
const OWNER: u8 = 1;

/// Whether there is something to draw in the layer named `layer`: in the world's, while the nav mesh is shown.
fn wants(layer: &str) -> bool {
    SHOW.load(Ordering::Relaxed) && is_world_layer(layer)
}

unsafe fn draw(d: &crate::profile::libs::gsys::model_scene::DebugDraw) {
    let Some((view, projection, _)) = d.view() else { return };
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

/// The nav mesh as it is shown: the kind of character it is seen as, the sections loaded, and each material (in the colour
/// it is drawn in, with how many of the drawn faces are in it and what it is to that character).
pub struct NavMeshDraw;

pub enum Property {
    Source(Source),
    ViewAs(Option<usize>),
}

impl Reflexible for NavMeshDraw {
    type Property = Property;

    fn gen_message(&self, ctx: &mut Context<Property>) {
        if !shown() {
            ctx.note("The nav mesh is hidden (View).");
            return;
        }
        let (sections, materials) = stats();
        ctx.text(&format!("Sections loaded: {sections}"));
        for (source, n) in sources().into_iter().flat_map(|counts| Source::ALL.into_iter().zip(counts)) {
            let (label, about) = match source {
                Source::Tile => ("Field tiles", "The field's own nav mesh, the tiles loaded now"),
                Source::Stage => ("Stage mesh", "The stage's one nav mesh"),
                Source::Object => ("Objects' meshes", "Made while playing, for single objects"),
            };
            ctx.check_box(Property::Source(source), &format!("{label}  ({n})"), about, source_shown(source));
        }
        let characters = characters();
        if !characters.is_empty() {
            let name = |v: Option<usize>| v.and_then(|i| characters.get(i)).map_or("Material", |n| n.as_str());
            let all = std::iter::once(None).chain((0..characters.len()).map(Some));
            let about = "By material, or by where a kind of character can go: the costs its paths are found with.";
            ctx.combo_box("View as", about, name(view_as()), all.map(|v| (Property::ViewAs(v), name(v).to_string())));
        }
        ctx.separator();
        ctx.scrolled(|ctx| {
            for (name, color, count, passage) in materials {
                ctx.colors(&[color]);
                let passage = match passage {
                    None => String::new(),
                    Some(Passage::Cost(c)) => format!("  cost x{c}"),
                    Some(Passage::LeaveOnly) => "  only left, not entered".to_string(),
                    Some(Passage::Closed) => "  closed".to_string(),
                };
                ctx.text(&format!("{name}  ({count}){passage}"));
            }
        });
    }

    fn listen_property_event(&mut self, event: PropertyEvent<Property>) {
        match event {
            PropertyEvent::Checked(Property::Source(source), on) => show_source(source, on),
            PropertyEvent::Chosen(Property::ViewAs(character)) => set_view_as(character),
            _ => {}
        }
    }
}
