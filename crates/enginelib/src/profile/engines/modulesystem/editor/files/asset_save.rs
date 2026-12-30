// Saving an edited file into the project's mod where the game finds it: a loose file as a loose file, a file
// a pack holds inside that pack (the pack written again with it), compressed as the game ships them, with the room the
// game gives it in the resource size table. On the game's main thread (the game's loads give the files edits start from).

use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{resource_size_table, zs_dic};
use crate::profile::libs::byaml::byml::{self, Byml};

/// The game's dictionaries, and the one its other files are compressed with (none in games without them).
const DICTIONARIES: &str = "Pack/ZsDic.pack";
const FILE_DICTIONARY: &str = "zs.zsdic";
const PACK_DICTIONARY: &str = "pack.zsdic";

/// Compressed as the game ships such a file: with its dictionary where the game has one, else plain.
fn compress(data: &[u8], dictionary: &str) -> Result<Vec<u8>, String> {
    match crate::profile::engines::modulesystem::ares::file_in_archive(DICTIONARIES, dictionary) {
        Some(dict) => zs_dic::compress_with_dict(data, &dict, zs_dic::LEVEL),
        None => zs_dic::compress(data, zs_dic::LEVEL),
    }
}

/// Adds the data file `path`, changed to `doc`, to `staged`: inside `pack` (a RomFS path without ".zs"), whose copy of the
/// file it is.
pub fn stage_in(staged: &mut ModBuilder, project: &Project, pack: &str, path: &str, doc: &Byml) -> Result<(), String> {
    stage_bytes(staged, project, Some(pack), path, byml::write(doc))
}

/// Adds the file `path`, changed to `source`, to `staged`: inside `archive` (a RomFS path without ".zs"), or loose.
pub fn stage_bytes(staged: &mut ModBuilder, project: &Project, archive: Option<&str>, path: &str, source: Vec<u8>) -> Result<(), String> {
    let table = resource_size_table::path(&project.romfs).ok_or("the resource size table was not found")?;
    let sizes = crate::profile::engines::modulesystem::engine::banc::bcett::base(staged, project, &table).ok_or_else(|| format!("{table} not found"))?;
    let mut sizes = resource_size_table::ResourceSizeTable::parse(&sizes)?;
    let file = game_path(path);
    if let Some(archive) = archive {
        let archive_zs = format!("{archive}.zs");
        let was = crate::profile::engines::modulesystem::engine::banc::bcett::base(staged, project, &archive_zs).ok_or_else(|| format!("{archive_zs} not found"))?;
        let now = crate::profile::libs::sead::archive_writer::with_file(&was, file, &source).map_err(|e| format!("{e} ({archive})"))?;
        if crate::profile::engines::modulesystem::editor::files::documents::ships_plain(project, archive) {
            staged.set(format!("romfs/{archive}"), now.clone());
        } else {
            let dictionary = if archive.ends_with(".pack") { PACK_DICTIONARY } else { FILE_DICTIONARY };
            staged.set(format!("romfs/{archive_zs}"), compress(&now, dictionary)?);
        }
        // The room the game gives the archive, grown as much as the archive grew.
        if let Some(given) = sizes.get(archive) {
            sizes.set(archive, given + now.len().saturating_sub(was.len()) as u32);
        }
        // Other archives may hold a file of this path too: only the archive is what was saved.
        staged.set_source(&archive_zs, now);
    } else if crate::profile::engines::modulesystem::editor::files::documents::ships_plain(project, file) {
        let was = std::fs::metadata(project.romfs.join(file)).map_or(0, |m| m.len() as usize);
        if let Some(given) = sizes.get(file) {
            sizes.set(file, given + source.len().saturating_sub(was) as u32);
        }
        staged.set(format!("romfs/{file}"), source);
    } else {
        let was = crate::profile::engines::modulesystem::engine::banc::bcett::base(staged, project, file).map_or(0, |b| b.len());
        staged.set(format!("romfs/{file}.zs"), compress(&source, FILE_DICTIONARY)?);
        // The room the game gives the file, grown as much as the file grew; for one it has no room for, the file and some.
        let size = sizes.get(file).map_or(source.len() as u32 + 0x1000, |given| given + source.len().saturating_sub(was) as u32);
        sizes.set(file, size);
        staged.set_source(path, source);
    }
    // Without a dictionary, as the game ships it: it reads the table before it has loaded its dictionaries.
    let sizes = sizes.write();
    staged.set(format!("romfs/{}.zs", game_path(&table)), zs_dic::compress(&sizes, zs_dic::LEVEL)?);
    staged.set_source(&table, sizes);
    Ok(())
}
