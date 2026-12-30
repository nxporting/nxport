// Saving edited terrain tiles into the project's mod: each edited tile as the game's tool encodes it, in its place in the
// archive of tiles the game loads it from (a zstd-compressed SARC, which holds the tiles of four neighbouring cells), the
// archive as a file of the mod. The heights' tiles are here; material_save has the materials' and shares the rest. On the
// game's main thread (the game's code encodes the tiles).

use crate::profile::engines::modulesystem::terrain::height_edit::{HeightEdit, Place};
use crate::horizon::fs::romfs::resolve_to_file;
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{resource_size_table, zs_dic};
use crate::profile::libs::sead::archive_writer;
use std::collections::BTreeMap;

/// The archive of a tile of the kind whose files end in `ext` (RomFS path, ".zs") and the end of its name in the archive: the
/// archive is named for its depth and the first of its four cells, the tile for its depth and its own cell.
fn archive_of(ext: &str, (field, level, index): &Place) -> (String, String) {
    (format!("TerrainArc/{field}/{level}{:08X}.{ext}.ta.zs", index & !3), format!("{level}{index:08X}.{ext}"))
}

/// An archive as the mod last made it, else the game's.
fn base_of(staged: &ModBuilder, project: &Project, path: &str) -> Option<Vec<u8>> {
    project.saved_source(staged, path).or_else(|| zstd::stream::decode_all(&std::fs::read(project.romfs.join(path)).ok()?[..]).ok())
}

/// The file of a tile of the kind `ext` the running game loads, none where the terrain has no such tile.
pub fn loaded_file(ext: &str, place: &Place) -> Option<Vec<u8>> {
    let (path, name) = archive_of(ext, place);
    let archive = zstd::stream::decode_all(&std::fs::read(resolve_to_file(&path)?).ok()?[..]).ok()?;
    let (files, _) = archive_writer::read(&archive).ok()?;
    files.iter().find(|f| f.name.ends_with(&name)).map(|f| f.data.to_vec())
}

/// The file of a tile of the kind `ext` in the game's own RomFS at `romfs`, as shipped (not as a mod has it).
pub fn game_file(romfs: &std::path::Path, ext: &str, place: &Place) -> Option<Vec<u8>> {
    let (path, name) = archive_of(ext, place);
    let archive = zstd::stream::decode_all(&std::fs::read(romfs.join(path)).ok()?[..]).ok()?;
    let (files, _) = archive_writer::read(&archive).ok()?;
    files.iter().find(|f| f.name.ends_with(&name)).map(|f| f.data.to_vec())
}

/// `archive` compressed as small as zstd goes.
fn compress(archive: &[u8]) -> Result<Vec<u8>, String> {
    let mut best: Option<Vec<u8>> = None;
    for level in 19..=22 {
        let z = zs_dic::compress(archive, level)?;
        if best.as_ref().is_none_or(|b| z.len() < b.len()) {
            best = Some(z);
        }
    }
    best.ok_or_else(|| "no compression level".into())
}

/// The room the game gives a terrain archive of `size` compressed bytes: the size to 32 bytes and 0x100 more, as its
/// size table has them for the shipped archives.
fn room_for(size: usize) -> u32 {
    (size.next_multiple_of(32) + 0x100) as u32
}

/// Adds to `staged` the archives of the tiles `edit` changed, with the heights they were given.
pub fn stage(staged: &mut ModBuilder, project: &Project, edit: &HeightEdit) -> Result<(), String> {
    let files = edit.tiles().map(|(place, tile)| Ok((place.clone(), tile.file()?))).collect::<Result<Vec<_>, String>>()?;
    stage_files(staged, project, "hght", files)
}

/// Adds to `staged` the archives of tiles of the kind `ext`, each with the file given for it.
pub(crate) fn stage_files(staged: &mut ModBuilder, project: &Project, ext: &str, files: Vec<(Place, Vec<u8>)>) -> Result<(), String> {
    let mut archives: BTreeMap<String, Vec<(String, Vec<u8>)>> = BTreeMap::new();
    for (place, file) in files {
        let (archive, name) = archive_of(ext, &place);
        archives.entry(archive).or_default().push((name, file));
    }
    let mut rooms = Vec::new();
    for (path, tiles) in archives {
        let mut archive = base_of(staged, project, &path).ok_or_else(|| format!("{path} not found"))?;
        for (name, file) in tiles {
            // The tile's name starts with a digit the archive's other names share.
            let (files, _) = archive_writer::read(&archive)?;
            let member = files.iter().find(|f| f.name.ends_with(&name)).ok_or_else(|| format!("{path} has no tile {name}"))?;
            archive = archive_writer::with_file(&archive, &member.name.clone(), &file).map_err(|e| format!("{e} ({path})"))?;
        }
        let compressed = compress(&archive)?;
        rooms.push((path.clone(), room_for(compressed.len())));
        staged.set(format!("romfs/{}.zs", game_path(&path)), compressed);
        staged.set_source(&path, archive);
    }
    stage_rooms(staged, project, &rooms)
}

/// Raises the resource size table's entries for the archives: the game makes the buffer a file is read into as large as
/// the table says (keyed by the file's name with ".zs"), and fails the load of a larger file.
fn stage_rooms(staged: &mut ModBuilder, project: &Project, rooms: &[(String, u32)]) -> Result<(), String> {
    let table = resource_size_table::path(&project.romfs).ok_or("the resource size table was not found")?;
    let bytes = crate::profile::engines::modulesystem::engine::banc::bcett::base(staged, project, &table).ok_or_else(|| format!("{table} not found"))?;
    let mut sizes = resource_size_table::ResourceSizeTable::parse(&bytes)?;
    for (path, room) in rooms {
        sizes.set(path, sizes.get(path).map_or(*room, |now| now.max(*room)));
    }
    let sizes = sizes.write();
    // Without a dictionary, as the game ships it: it reads the table before it has loaded its dictionaries.
    staged.set(format!("romfs/{}.zs", game_path(&table)), zs_dic::compress(&sizes, zs_dic::LEVEL)?);
    staged.set_source(&table, sizes);
    Ok(())
}
