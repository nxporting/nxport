// Saving painted material maps into the project's mod: each edited tile as the game's tool encodes it, in its archive (as
// height_save does for heights), with the room the game reads the archive into raised.

use super::height_save::stage_files;
use super::material_edit::MaterialEdit;
use crate::horizon::fs::mod_writer::{ModBuilder, Project};

/// Adds to `staged` the archives of the tiles `edit` changed, with the texels they were given.
pub fn stage(staged: &mut ModBuilder, project: &Project, edit: &MaterialEdit) -> Result<(), String> {
    let files = edit.tiles().map(|(place, tile)| Ok((place.clone(), tile.file()?))).collect::<Result<Vec<_>, String>>()?;
    stage_files(staged, project, "mate", files)
}
