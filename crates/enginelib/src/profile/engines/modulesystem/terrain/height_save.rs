// Saving edited terrain tiles into the project's mod: each edited tile as the game's tool encodes it, in its place in the
// archive of tiles the game loads it from (a zstd-compressed SARC, which holds the tiles of four neighbouring cells), the
// archive as a file of the mod. The heights' tiles are here; material_save has the materials' and shares the rest. On the
// game's main thread (the game's code encodes the tiles).

use crate::profile::engines::modulesystem::terrain::height_edit::{HeightEdit, Place};
use crate::horizon::fs::romfs::resolve_to_file;
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{resource_size_table::ModSizes, zs_dic::ZsDic};
use crate::profile::libs::sead::resource::archive_writer;
use std::collections::BTreeMap;

/// The archive of a tile of the kind whose files end in `ext` (RomFS path, ".zs") and the end of its name in the archive: the
/// archive is named for its depth and the first of its four cells, the tile for its depth and its own cell.
fn archive_of(ext: &str, (field, level, index): &Place) -> (String, String) {
    (format!("TerrainArc/{field}/{level}{:08X}.{ext}.ta.zs", index & !3), format!("{level}{index:08X}.{ext}"))
}

/// The file of a tile of the kind `ext` the running game loads, none where the terrain has no such tile.
pub fn loaded_file(ext: &str, place: &Place) -> Option<Vec<u8>> {
    let (path, name) = archive_of(ext, place);
    let archive = ZsDic::instance().ok()?.decompress(&std::fs::read(resolve_to_file(&path)?).ok()?).ok()?;
    member(&archive, &name)
}

/// The file of a tile of the kind `ext` as the game ships it (not as a mod has it).
pub fn shipped_file(ext: &str, place: &Place) -> Option<Vec<u8>> {
    let (path, name) = archive_of(ext, place);
    member(&ZsDic::instance().ok()?.shipped(&path).ok()??, &name)
}

/// The tile whose name ends in `name`: it starts with a digit the archive's other names share.
fn member(archive: &[u8], name: &str) -> Option<Vec<u8>> {
    let (files, _) = archive_writer::read(archive).ok()?;
    files.into_iter().find(|f| f.name.ends_with(name)).map(|f| f.data)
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
    let mut sizes = ModSizes::read(staged, project)?;
    let zs = ZsDic::of(&project.romfs)?;
    for (path, tiles) in archives {
        let mut archive = match project.saved_source(staged, &path) {
            Some(saved) => saved,
            None => zs.shipped(&path)?.ok_or_else(|| format!("{path} not found"))?,
        };
        for (name, file) in tiles {
            // The tile's name starts with a digit the archive's other names share.
            let (files, _) = archive_writer::read(&archive)?;
            let member = files.iter().find(|f| f.name.ends_with(&name)).ok_or_else(|| format!("{path} has no tile {name}"))?;
            archive = archive_writer::with_file(&archive, &member.name.clone(), &file).map_err(|e| format!("{e} ({path})"))?;
        }
        let compressed = zs.compress(&path, &archive)?;
        // The table names these with ".zs", for the file as it is on disk.
        sizes.give(staged, &path, compressed.len())?;
        staged.set(format!("romfs/{}.zs", game_path(&path)), compressed);
        staged.set_source(&path, archive);
    }
    sizes.stage(staged)
}
