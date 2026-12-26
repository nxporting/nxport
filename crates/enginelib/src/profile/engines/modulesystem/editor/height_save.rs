// Saving edited terrain heights into the project's mod: each edited tile as the game's tool encodes it, in its place in the
// archive of tiles the game loads it from (a zstd-compressed SARC, which holds the tiles of four neighbouring cells), the
// archive as a file of the mod. On the game's main thread (the game's code encodes the tiles).

use super::height_edit::HeightEdit;
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::zs_dic;
use crate::profile::engines::modulesystem::terrain::tile_tree::Tile;
use crate::profile::libs::sarc_writer;
use std::collections::BTreeMap;

/// The archive of a tile (RomFS path, ".zs") and the end of its name in the archive: the archive is named for its depth and
/// the first of its four cells, the tile for its depth and its own cell.
fn archive_of(field: &str, tile: &Tile) -> (String, String) {
    (format!("TerrainArc/{field}/{}{:08X}.hght.ta.zs", tile.level, tile.index & !3), format!("{}{:08X}.hght", tile.level, tile.index))
}

/// An archive as the mod last made it, else the game's.
fn base_of(staged: &ModBuilder, project: &Project, path: &str) -> Option<Vec<u8>> {
    project.saved_source(staged, path).or_else(|| zstd::stream::decode_all(&std::fs::read(project.romfs.join(path)).ok()?[..]).ok())
}

/// `archive` compressed to exactly `size` bytes: the game takes an archive's compressed size from its scene file and reads
/// no more or less than that, so the frame is made as small as zstd goes and a skippable frame fills what is left.
fn compress_to(archive: &[u8], size: usize) -> Result<Vec<u8>, String> {
    let mut best: Option<Vec<u8>> = None;
    for level in 19..=22 {
        let z = zs_dic::compress(archive, level)?;
        if best.as_ref().is_none_or(|b| z.len() < b.len()) {
            best = Some(z);
        }
    }
    let mut z = best.ok_or("no compression level")?;
    const SKIPPABLE: u32 = 0x184d_2a50;
    let room = size.checked_sub(z.len()).filter(|&r| r == 0 || r >= 8).ok_or_else(|| format!("the edited archive compresses to {} bytes, more than the {size} the game reads", z.len()))?;
    if room > 0 {
        z.extend_from_slice(&SKIPPABLE.to_le_bytes());
        z.extend_from_slice(&(room as u32 - 8).to_le_bytes());
        z.resize(size, 0);
    }
    Ok(z)
}

/// Adds to `staged` the archives of the tiles `edit` changed, with them as they are now.
pub fn stage(staged: &mut ModBuilder, project: &Project, edit: &HeightEdit) -> Result<(), String> {
    let field = crate::profile::libs::phive_static_compound::field().ok_or("the game's current field is not known")?;
    let mut archives: BTreeMap<String, Vec<(String, Vec<u8>)>> = BTreeMap::new();
    for tile in edit.tiles() {
        let (archive, name) = archive_of(&field, tile);
        archives.entry(archive).or_default().push((name, HeightEdit::file_of(tile)?));
    }
    for (path, tiles) in archives {
        let mut archive = base_of(staged, project, &path).ok_or_else(|| format!("{path} not found"))?;
        for (name, file) in tiles {
            // The tile's name starts with a digit the archive's other names share.
            let (files, _) = sarc_writer::read(&archive)?;
            let member = files.iter().find(|f| f.name.ends_with(&name)).ok_or_else(|| format!("{path} has no tile {name}"))?;
            archive = sarc_writer::with_file(&archive, &member.name.clone(), &file).map_err(|e| format!("{e} ({path})"))?;
        }
        let size = std::fs::metadata(project.romfs.join(&path)).map_err(|e| format!("{path}: {e}"))?.len() as usize;
        staged.set(format!("romfs/{}.zs", game_path(&path)), compress_to(&archive, size)?);
        staged.set_source(&path, archive);
    }
    Ok(())
}
