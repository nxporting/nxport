// The ground's collision under edited heights: a map section's static compound file (.bphsc) has the ground as one mesh, whose
// vertices lie on the heights the terrain had when it was made. Each goes up and down with the height under it, in the
// sections the game has loaded (it loads the files in place) and in the files saved. On the game's main thread, between frames.

use super::bphsc;
use super::height_edit::HeightEdit;
use crate::horizon::fs::mod_writer::{ModBuilder, Project};
use crate::profile::libs::hknp_mesh_shape::HknpMeshShape;
use crate::profile::libs::phive_static_compound::{self, ground_mesh, StaticCompoundSet};
use std::collections::HashMap;

/// The heights the vertices of a section's ground have without the edits, by the mesh's sections.
type Heights = Vec<Vec<f32>>;

#[derive(Default)]
pub struct GroundCollision {
    /// By the file (RomFS path, ".zs").
    without: HashMap<String, Heights>,
    /// The loaded sections that have the edits, and the count of edits they have.
    done: Vec<u64>,
    edits: usize,
}

/// Gives the ground of `file` its heights without the edits (`without`, read from it where not known) and what `edit` adds.
/// Where in the file the ground's mesh is, if it changed.
fn follow(file: &mut [u8], path: &str, field: &str, edit: &HeightEdit, without: &mut HashMap<String, Heights>) -> Result<Option<usize>, String> {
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
    Ok(mesh.set_heights(height)?.map(|_| at))
}

impl GroundCollision {
    /// Brings the loaded sections' ground up to `edit`: after a change, and where the game has loaded a section since.
    pub fn keep(&mut self, edit: &HeightEdit) -> Result<(), String> {
        if edit.edits() == 0 {
            return Ok(());
        }
        let sets: Vec<(StaticCompoundSet, u32)> = StaticCompoundSet::all();
        let ids: Vec<u64> = sets.iter().map(|(set, id)| set.0 ^ u64::from(*id) << 48).collect();
        if self.edits == edit.edits() && self.done == ids {
            return Ok(());
        }
        let field = phive_static_compound::field().ok_or("the game's current field is not known")?;
        for (set, _) in &sets {
            let (Some((base, size)), Some(path)) = (set.loaded_file(), set.path()) else { continue };
            if !crate::guest::memory::all_readable(base, size as u64) {
                continue;
            }
            // SAFETY: the loaded file, found readable; the game steps its physics during a frame, not between two.
            let file = unsafe { std::slice::from_raw_parts_mut(base as *mut u8, size) };
            if let Some(at) = follow(file, &format!("{path}.zs"), &field, edit, &mut self.without)? {
                set.ground_changed(at)?;
            }
        }
        (self.edits, self.done) = (edit.edits(), ids);
        Ok(())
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
