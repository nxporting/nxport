// The ground's collision under edited heights: a map section's static compound file (.bphsc) has the ground as one mesh, whose
// vertices lie on the heights the terrain had when it was made. Each goes up and down with the height under it, in the
// files saved. In the sections the game has loaded the ground gets a mesh the game makes of finer triangles, so that it follows
// the edit where the file's are large. On the game's main thread, between frames; the bodies get theirs before the physics
// world's next step, or at once while the world is frozen and has none.

use super::bphsc;
use super::height_edit::{Changed, HeightEdit};
use super::mesh_refine::Triangles;
use crate::horizon::fs::mod_writer::{ModBuilder, Project};
use crate::profile::libs::hknp_mesh_shape::HknpMeshShape;
use crate::profile::libs::hknp_mesh_shape_build;
use crate::profile::libs::hknp_shape::HknpShape;
use crate::profile::libs::hknp_world::HknpWorld;
use crate::profile::libs::phive_static_compound::{self, ground_mesh, StaticCompoundSet};
use crate::profile::libs::phive_system::PhiveSystem;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

/// The shape a loaded section's ground gets before the physics world's next step.
struct Change {
    set: Loaded,
    /// Where the file has the ground's mesh.
    mesh: usize,
    /// Made from the edited ground; the file's own where nothing of it is edited any more.
    made: Option<HknpShape>,
}

/// The changes the world has not taken up yet, and the shapes made for the loaded sections whose ground has one.
struct Shapes {
    changes: Vec<Change>,
    made: Vec<(Loaded, HknpShape)>,
}

static SHAPES: Mutex<Shapes> = Mutex::new(Shapes { changes: Vec::new(), made: Vec::new() });

/// Before a step of `world`: the bodies of the sections still loaded get their shapes.
fn apply(world: HknpWorld) {
    let mut shapes = SHAPES.lock().unwrap();
    if shapes.changes.is_empty() {
        return;
    }
    let loaded = loaded();
    let bodies = world.bodies();
    shapes.made.retain(|(set, _)| loaded.contains(set));
    for change in std::mem::take(&mut shapes.changes) {
        let file = change.set.2.filter(|_| loaded.contains(&change.set)).map(|(base, _)| HknpShape(base + change.mesh as u64));
        let had = shapes.made.iter().find(|(set, _)| *set == change.set).map(|(_, shape)| *shape).or(file);
        match bodies.iter().find(|b| had.is_some() && b.shape() == had) {
            Some(body) => {
                let (Some(was), Some(shape)) = (had, change.made.or(file)) else { continue };
                if !hknp_mesh_shape_build::hold(was, shape) {
                    println!("[!] Ground collision: a section's ground is not held as expected");
                    change.made.into_iter().for_each(HknpShape::release);
                    continue;
                }
                shapes.made.retain(|(set, _)| *set != change.set);
                shapes.made.extend(change.made.map(|shape| (change.set, shape)));
                // The shape it had goes with the body's reference to it.
                super::physics_draw::shape_changed(was);
                world.set_body_shape(*body, shape);
            }
            None if file.is_some() => println!("[!] Ground collision: a section's ground is not in the physics world"),
            None => {}
        }
        // The body holds it now, or nothing does.
        if let Some(shape) = change.made {
            shape.release();
        }
    }
}

/// The loaded sections.
fn loaded() -> Vec<Loaded> {
    StaticCompoundSet::all().into_iter().map(|(set, id)| (set.0, id, set.loaded_file())).collect()
}

/// How far the games' own ground collision is from the terrain inside a triangle, in metres: half of the triangles are off by
/// less, the large ones like the small (measured on TotK's).
const OFF: f32 = 0.045;
/// The shortest that a triangle's longest side is in the games' ground collision, in metres.
const SHORTEST: f32 = 1.0;

/// The ground of a section, whose corner is `corner`, with what `changed` adds: finer than `ground` where moving its vertices
/// would leave out some of that.
fn edited(ground: &Triangles, corner: [f32; 2], changed: &Changed) -> Triangles {
    let mut out = ground.clone();
    let place = |v: [f32; 3]| [corner[0] + v[0], corner[1] + v[2]];
    out.refine(|t| Triangles::longest_side(t) > SHORTEST && changed.bends_in(t.map(place), OFF));
    for v in &mut out.vertices {
        let [x, z] = place(*v);
        v[1] += changed.at(x, z);
    }
    out
}

/// A shape the game makes of `ground`, in place of `was`.
fn make(ground: &Triangles, was: HknpShape) -> Result<HknpShape, String> {
    let vertices: Vec<[f32; 4]> = ground.vertices.iter().map(|v| [v[0], v[1], v[2], 0.0]).collect();
    let triangles: Vec<[u32; 4]> = ground.triangles.iter().map(|&([a, b, c], tag)| [a, b, c, tag]).collect();
    hknp_mesh_shape_build::build(&vertices, &triangles, was).ok_or_else(|| "the game made no collision mesh".to_string())
}

/// The heights the vertices of a section's ground have without the edits, by the mesh's sections.
type Heights = Vec<Vec<f32>>;

/// A set, its id, and where its file is in memory with its size, once it is.
type Loaded = (u64, u32, Option<(u64, usize)>);

#[derive(Default)]
pub struct GroundCollision {
    /// By the file (RomFS path, ".zs").
    without: HashMap<String, Heights>,
    /// The ground of the loaded files that have edits, as it is without them.
    grounds: HashMap<String, Triangles>,
    /// The loaded sections that have the edits (the set, its id, its file in memory), and the count of edits they have.
    done: Vec<Loaded>,
    edits: usize,
    /// What is wrong with a section's ground since the last change, by its file.
    problems: BTreeMap<String, String>,
}

/// Gives the ground of `file` its heights without the edits (`without`, read from it where not known) and what `edit` adds.
/// Where in the file the ground's mesh is, if it changed, and how many of its sections are too steep for their heights.
fn follow(file: &mut [u8], path: &str, field: &str, edit: &HeightEdit, without: &mut HashMap<String, Heights>) -> Result<Option<(usize, usize)>, String> {
    let Some((at, corner, size)) = ground_mesh(file) else { return Ok(None) };
    let area = [corner[0], corner[1], corner[0] + size[0], corner[1] + size[1]];
    let changed = edit.changed_in(field, area)?;
    let mut mesh = HknpMeshShape::new(file, at);
    if !without.contains_key(path) {
        if changed.is_empty() {
            return Ok(None);
        }
        without.insert(path.to_string(), mesh.all_vertices()?.into_iter().map(|s| s.into_iter().map(|v| v[1]).collect()).collect());
    }
    let without = &without[path];
    let height = |section: usize, i: usize, v: [f32; 3]| without[section][i] + changed.at(corner[0] + v[0], corner[1] + v[2]);
    let fitted = mesh.set_heights(height)?;
    Ok(fitted.map(|f| (at, f.limited)))
}

impl GroundCollision {
    /// Brings the loaded sections' ground up to `edit`: after a change, and where the game has loaded a section since.
    pub fn keep(&mut self, edit: &HeightEdit) -> Result<(), String> {
        if edit.edits() == 0 {
            return Ok(());
        }
        let world = PhiveSystem::instance().and_then(|s| s.dynamics_framework()).and_then(|f| f.world(0)).and_then(|w| w.hknp_world());
        let world = world.ok_or("the physics world was not found")?;
        if super::freeze::frozen() && world.is_idle() {
            apply(world);
        }
        let mut ids = loaded();
        if self.edits == edit.edits() && self.done == ids {
            return Ok(());
        }
        let field = phive_static_compound::field().ok_or("the game's current field is not known")?;
        if self.edits != edit.edits() {
            self.done.clear();
            self.problems.clear();
        }
        let done = std::mem::take(&mut self.done);
        let mut shapes = SHAPES.lock().unwrap();
        for id in ids.iter_mut().filter(|id| !done.contains(id)) {
            let Some((base, size)) = id.2 else { continue };
            let Some(path) = StaticCompoundSet(id.0).path().filter(|_| crate::guest::memory::all_readable(base, size as u64)) else {
                // Looked at again the next time.
                id.2 = None;
                continue;
            };
            // SAFETY: the loaded file, found readable, which nothing writes.
            let file = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
            // One section's error is no other's.
            match self.shape(file, &path, &field, edit) {
                Ok(Some((mesh, made))) => {
                    // One not taken up yet is of an earlier edit.
                    let (old, rest) = std::mem::take(&mut shapes.changes).into_iter().partition(|c| c.set == *id);
                    shapes.changes = rest;
                    old.into_iter().filter_map(|c: Change| c.made).for_each(HknpShape::release);
                    if made.is_some() || shapes.made.iter().any(|(set, _)| set == id) {
                        shapes.changes.push(Change { set: *id, mesh, made });
                    }
                }
                Ok(None) => {}
                Err(e) => drop(self.problems.insert(path, format!("Collision: {e}."))),
            }
        }
        if !shapes.changes.is_empty() {
            world.before_next_step(apply);
        }
        (self.edits, self.done) = (edit.edits(), ids);
        Ok(())
    }

    /// The shape of a loaded file's ground with the edits (none where it has none now), and where the file has its own; None
    /// where no edit has touched it.
    fn shape(&mut self, file: &[u8], path: &str, field: &str, edit: &HeightEdit) -> Result<Option<(usize, Option<HknpShape>)>, String> {
        let Some((at, corner, size)) = ground_mesh(file) else { return Ok(None) };
        let changed = edit.changed_in(field, [corner[0], corner[1], corner[0] + size[0], corner[1] + size[1]])?;
        if changed.is_empty() {
            return Ok(None);
        }
        if !self.grounds.contains_key(path) {
            let (vertices, triangles) = HknpMeshShape::new(&mut file.to_vec(), at).triangles()?;
            self.grounds.insert(path.to_string(), Triangles { vertices, triangles });
        }
        let ground = &self.grounds[path];
        let now = edited(ground, corner, &changed);
        let made = (now != *ground).then(|| make(&now, HknpShape(file.as_ptr() as u64 + at as u64))).transpose()?;
        Ok(Some((at, made)))
    }

    /// What to tell of the ground's collision, if something is wrong with it.
    pub fn problem(&self) -> Option<&str> {
        self.problems.values().next().map(String::as_str)
    }

    /// Adds to `staged` the files of the sections with edited ground, loaded or not.
    pub fn stage(&mut self, staged: &mut ModBuilder, project: &Project, edit: &HeightEdit) -> Result<(), String> {
        let mut files: Vec<(String, String)> = Vec::new();
        for (field, area) in edit.areas() {
            files.extend(phive_static_compound::section_files(&field, area).into_iter().map(|path| (field.clone(), path)));
        }
        files.sort();
        files.dedup();
        for (field, path) in files {
            let Some((mut file, dictionary)) = bphsc::source(staged, project, &path)? else { continue };
            follow(&mut file, &path, &field, edit, &mut self.without)?;
            // Also where it does not change now: an edit undone since the last save is taken out of the file.
            if self.without.contains_key(&path) && bphsc::source(staged, project, &path)?.is_some_and(|(was, _)| was != file) {
                bphsc::put(staged, &path, file, &dictionary)?;
            }
        }
        Ok(())
    }
}
