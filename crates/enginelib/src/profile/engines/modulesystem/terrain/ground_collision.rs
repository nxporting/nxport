// The ground's collision under edited heights: a map section's static compound file (.bphsc) has the ground as one mesh, whose
// vertices lie on the heights the terrain had when it was made. An edited section gets a mesh the game's own builder makes of
// it, with finer triangles where the file's are too large to follow the edit: in the files saved, and in the sections the
// game has loaded. On the game's main thread; the bodies get theirs before the physics world's next step, or in the module
// calc while the world is frozen and has none.

use crate::profile::engines::modulesystem::scene::static_compound_body_mgr::{self, StaticCompoundBodyMgr};
use crate::profile::engines::modulesystem::ares::zs_dic::ZsDic;
use crate::profile::engines::modulesystem::ares::resource_size_table::ModSizes;
use crate::profile::engines::modulesystem::engine::physics::{bphsc, physics_draw};
use crate::profile::engines::modulesystem::terrain::ground_materials::{self, usage, Elsewhere, Entry, Palette, Shipped};
use crate::profile::engines::modulesystem::terrain::height_edit::{Changed, HeightEdit, Place};
use crate::profile::engines::modulesystem::terrain::material_edit::{MaterialEdit, Painted};
use crate::profile::engines::modulesystem::terrain::mesh_refine::Triangles;
use crate::profile::engines::modulesystem::terrain::standing;
use crate::profile::libs::tera::material_map_resource::Texel;
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::libs::hknp::mesh_shape::HknpMeshShape;
use crate::profile::libs::hknp::mesh_shape_build;
use crate::profile::libs::hknp::mesh_shape_file::{materials, shape_file_with};
use crate::profile::libs::hknp::shape::HknpShape;
use crate::profile::libs::hknp::world::HknpWorld;
use crate::profile::libs::phive::static_compound::{StaticCompound};
use crate::profile::libs::phive::static_compound_file::ground_mesh;
use crate::profile::libs::phive::static_compound_file::Bphsc;
use crate::profile::libs::phive::system::System;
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
    let characters = physics_draw::characters(&bodies);
    for change in std::mem::take(&mut shapes.changes) {
        let file = change.set.2.filter(|_| loaded.contains(&change.set)).map(|(base, _)| HknpShape(base + change.mesh as u64));
        let had = shapes.made.iter().find(|(set, _)| *set == change.set).map(|(_, shape)| *shape).or(file);
        match bodies.iter().find(|b| had.is_some() && b.shape() == had) {
            Some(body) => {
                let (Some(was), Some(shape)) = (had, change.made.or(file)) else { continue };
                // The file's mesh is in the file, one made here a block of its own.
                let file_bytes = change.set.2.filter(|&(base, size)| crate::guest::memory::all_readable(base, size as u64));
                // SAFETY: the loaded file, found readable, which nothing writes.
                let file_bytes = file_bytes.map(|(base, size)| unsafe { std::slice::from_raw_parts(base as *const u8, size) });
                let mesh = |s: HknpShape| if Some(s) == file { Some(HknpMeshShape::new(file_bytes?, change.mesh)) } else { Some(HknpMeshShape::new(mesh_shape_build::bytes(s)?, 0)) };
                let area = file_bytes.and_then(ground_mesh);
                let over = area.zip(mesh(was)).map(|((_, corner, size), ground)| standing::over(&characters, body, &ground, corner, size)).unwrap_or_default();
                if !mesh_shape_build::hold(was, shape) {
                    println!("[!] Ground collision: a section's ground is not held as expected");
                    change.made.into_iter().for_each(HknpShape::release);
                    continue;
                }
                shapes.made.retain(|(set, _)| *set != change.set);
                shapes.made.extend(change.made.map(|shape| (change.set, shape)));
                // The shape it had goes with the body's reference to it.
                physics_draw::shape_changed(was);
                world.set_body_shape(*body, shape);
                if let Some(ground) = mesh(shape) {
                    standing::raise(over, body, &ground);
                }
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
    StaticCompound::all().into_iter().map(|(set, id)| (set.0, id, set.loaded_file())).collect()
}

/// How far the games' own ground collision is from the terrain inside a triangle, in metres: half of the triangles are off by
/// less, the large ones like the small (measured on TotK's).
const OFF: f32 = 0.045;
/// The shortest that a triangle's longest side is in the games' ground collision, in metres.
const SHORTEST: f32 = 1.0;

/// The ground of a section, whose corner is `corner`, with what `changed` adds and the physics materials `painted` gives (see
/// `ground_materials`): finer than `ground` where moving its vertices would leave out some of the height, and along the border
/// of the paint.
fn edited(ground: &Triangles, corner: [f32; 2], changed: &Changed, painted: Option<&Painted>) -> Triangles {
    let mut out = ground.clone();
    let place = |v: [f32; 3]| [corner[0] + v[0], corner[1] + v[2]];
    out.refine(|t| {
        let long = Triangles::longest_side(t);
        let corners = t.map(place);
        (long > SHORTEST && changed.bends_in(corners, OFF)) || painted.is_some_and(|p| long > p.spacing() && p.mixed(corners))
    });
    for v in &mut out.vertices {
        let [x, z] = place(*v);
        v[1] += changed.at(x, z);
    }
    out
}

/// A shape the game makes of `ground`.
fn make(ground: &Triangles) -> Result<HknpShape, String> {
    let vertices: Vec<[f32; 4]> = ground.vertices.iter().map(|v| [v[0], v[1], v[2], 0.0]).collect();
    let triangles: Vec<[u32; 4]> = ground.triangles.iter().map(|&([a, b, c], tag)| [a, b, c, tag]).collect();
    mesh_shape_build::build(&vertices, &triangles).ok_or_else(|| "the game made no collision mesh".to_string())
}

/// A set, its id, and where its file is in memory with its size, once it is.
type Loaded = (u64, u32, Option<(u64, usize)>);

#[derive(Default)]
pub struct GroundCollision {
    /// The ground of the files that have edits, as it is without them (by RomFS path, ".zs").
    grounds: HashMap<String, Triangles>,
    /// Its part of those saved, as it was before.
    parts: HashMap<String, Vec<u8>>,
    /// The loaded sections that have the edits (the set, its id, its file in memory), and the count of edits they have.
    done: Vec<Loaded>,
    edits: usize,
    /// What is wrong with a section's ground since the last change, by its file.
    problems: BTreeMap<String, String>,
    /// The ground of the files as the game ships it (by RomFS path, ".zs"; none where a file has none), and the material tiles
    /// as it ships them.
    shipped: HashMap<String, Option<Shipped>>,
    tiles: HashMap<Place, Vec<Texel>>,
    elsewhere: Elsewhere,
}

/// Each frame, in the game's module calc, where no physics job runs: a world that stands still has no next step, so the bodies get
/// their shapes here.
pub fn apply_while_frozen() {
    if SHAPES.lock().unwrap().changes.is_empty() || !crate::profile::engines::modulesystem::engine::system::map_edit_pause::frozen() {
        return;
    }
    let world = System::instance().and_then(|s| s.dynamics_framework()).and_then(|f| f.world(0)).and_then(|w| w.hknp_world());
    if let Some(world) = world.filter(HknpWorld::is_idle) {
        apply(world);
    }
}

impl GroundCollision {
    /// Brings the loaded sections' ground up to `edit`: after a change, and where the game has loaded a section since.
    pub fn keep(&mut self, edit: &HeightEdit, paint: &MaterialEdit) -> Result<(), String> {
        let edits = edit.edits() + paint.edits();
        if edits == 0 {
            self.problems.clear();
            return Ok(());
        }
        let world = System::instance().and_then(|s| s.dynamics_framework()).and_then(|f| f.world(0)).and_then(|w| w.hknp_world());
        let world = world.ok_or("the physics world was not found")?;
        let mut ids = loaded();
        if self.edits == edits && self.done == ids {
            return Ok(());
        }
        let field = static_compound_body_mgr::field().ok_or("the game's current field is not known")?;
        if self.edits != edits {
            self.done.clear();
            self.problems.clear();
        }
        let done = std::mem::take(&mut self.done);
        let mut shapes = SHAPES.lock().unwrap();
        // A shape goes with its section, which can come back in the same place.
        shapes.made.retain(|(set, _)| ids.contains(set));
        for id in ids.iter_mut().filter(|id| !done.contains(id)) {
            let Some((base, size)) = id.2 else { continue };
            let Some(path) = StaticCompoundBodyMgr::instance().and_then(|m| m.path_of(StaticCompound(id.0))).map(|p| format!("{p}.zs")).filter(|_| crate::guest::memory::all_readable(base, size as u64)) else {
                // Looked at again the next time.
                id.2 = None;
                continue;
            };
            // SAFETY: the loaded file, found readable, which nothing writes.
            let file = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
            // One section's error is no other's.
            match self.shape(file, &path, &field, edit, paint, false) {
                Ok(Some((mesh, made, _))) => {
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
        (self.edits, self.done) = (edits, ids);
        Ok(())
    }

    /// The shape of a file's ground with the edits (none where it has none now), where the file has its own, and the entries
    /// its materials need where they are more than it has (where `can_add`: a physics material it lacks gets the entry it has in the
    /// nearest ground); None where no edit has touched it.
    #[allow(clippy::type_complexity)]
    fn shape(
        &mut self,
        file: &[u8],
        path: &str,
        field: &str,
        edit: &HeightEdit,
        paint: &MaterialEdit,
        can_add: bool,
    ) -> Result<Option<(usize, Option<HknpShape>, Option<Vec<Entry>>)>, String> {
        let Some((at, corner, size)) = ground_mesh(file) else { return Ok(None) };
        let area = [corner[0], corner[1], corner[0] + size[0], corner[1] + size[1]];
        let changed = edit.changed_in(field, area)?;
        let painted = paint.painted_in(field, area, &mut self.tiles)?;
        if changed.is_empty() && painted.is_empty() && !self.grounds.contains_key(path) {
            return Ok(None);
        }
        let entries = materials(Bphsc::parse(file)?.ground().ok_or("a static compound file has no ground")?)?;
        if !self.grounds.contains_key(path) {
            let (vertices, triangles) = HknpMeshShape::new(file, at).triangles()?;
            self.grounds.insert(path.to_string(), Triangles { vertices, triangles });
        }
        let ground = &self.grounds[path];
        let mut now = edited(ground, corner, &changed, Some(&painted).filter(|p| !p.is_empty()));
        let mut grown = None;
        if !painted.is_empty() {
            if !self.shipped.contains_key(path) {
                let shipped = ZsDic::instance()?.shipped(path)?.map(|f| Shipped::read(&f)).transpose()?.flatten();
                self.shipped.insert(path.to_string(), shipped);
            }
            if let Some(shipped) = &self.shipped[path] {
                let used = usage(&entries, &ground.triangles);
                let (elsewhere, mut failed) = (&mut self.elsewhere, None);
                let mut others = |m: u32| elsewhere.nearest(field, corner, size, m).unwrap_or_else(|e| {
                    failed = Some(e);
                    None
                });
                let mut palette = Palette::new(entries.clone(), &used, if can_add { Some(&mut others) } else { None });
                ground_materials::retag(&mut now, |v| [corner[0] + v[0], corner[1] + v[2]], &|x, z| painted.target(x, z), shipped, &mut palette);
                if !palette.missing.is_empty() {
                    // The held shape has the materials of the file it was made from.
                    let what = if can_add { "keeps its surface: no ground here has the painted one" } else { "gets its painted surface at the next load" };
                    self.problems.insert(path.to_string(), format!("Collision: this ground {what}."));
                }
                grown = (palette.entries.len() > entries.len()).then_some(palette.entries);
                if let Some(e) = failed {
                    return Err(e);
                }
            }
        }
        let made = (now != *ground).then(|| make(&now)).transpose()?;
        Ok(Some((at, made, grown)))
    }

    /// What to tell of the ground's collision, if something is wrong with it.
    pub fn problem(&self) -> Option<&str> {
        self.problems.values().next().map(String::as_str)
    }

    /// Adds to `staged` the files of the sections with edited ground, loaded or not.
    pub fn stage(&mut self, staged: &mut ModBuilder, project: &Project, edit: &HeightEdit, paint: &MaterialEdit) -> Result<(), String> {
        let mut files: Vec<(String, String)> = Vec::new();
        let mut sizes = ModSizes::read(staged, project)?;
        for (field, area) in edit.areas().into_iter().chain(paint.areas()) {
            files.extend(static_compound_body_mgr::section_files(&field, area).into_iter().map(|path| (field.clone(), path)));
        }
        files.sort();
        files.dedup();
        for (field, path) in files {
            let Some(was) = bphsc::source(staged, project, &path)? else { continue };
            let Some((_, made, entries)) = self.shape(&was, &path, &field, edit, paint, true)? else { continue };
            let mut file = Bphsc::parse(&was)?;
            if !self.parts.contains_key(&path) {
                self.parts.insert(path.clone(), file.ground().ok_or("a static compound file has no ground")?.to_vec());
            }
            let part = &self.parts[&path];
            // The part as it was where no edit is left: one undone since the last save is taken out of the file.
            let ground = match made {
                Some(shape) => {
                    let ground = mesh_shape_build::bytes(shape).ok_or_else(|| "the made collision mesh cannot be read".to_string());
                    let ground = ground.and_then(|bytes| shape_file_with(part, &HknpMeshShape::new(bytes, 0), entries.as_deref()));
                    shape.release();
                    ground?
                }
                None => part.clone(),
            };
            file.set_ground(ground)?;
            let file = file.write();
            if file != was {
                sizes.give(staged, game_path(&path), file.len())?;
                bphsc::put(staged, project, &path, file)?;
            }
        }
        sizes.stage(staged)
    }
}
