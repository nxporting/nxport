// Saving an edited data file (BYML) into the project's mod where the game finds it: a loose file as a loose file, a file
// a pack holds inside that pack (the pack written again with it), compressed as the game ships them, with the room the
// game gives it in the resource size table. On the game's main thread (the game's loads give the files edits start from).

use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{resource_size_table, zs_dic};
use crate::profile::engines::modulesystem::editor::byml::{self, Byml};

/// The game's dictionaries, and the one its other files are compressed with (none in games without them).
const DICTIONARIES: &str = "Pack/ZsDic.pack";
const FILE_DICTIONARY: &str = "zs.zsdic";
const PACK_DICTIONARY: &str = "pack.zsdic";

/// Compressed as the game ships such a file: with its dictionary where the game has one, else plain.
fn compress(data: &[u8], dictionary: &str) -> Result<Vec<u8>, String> {
    match super::with(|b| b.file_in_archive(DICTIONARIES, dictionary)).flatten() {
        Some(dict) => zs_dic::compress_with_dict(data, &dict, zs_dic::LEVEL),
        None => zs_dic::compress(data, zs_dic::LEVEL),
    }
}

/// Adds the data file `path` (the path the game loads it by), changed to `doc`, to `staged`.
pub fn stage(staged: &mut ModBuilder, project: &Project, path: &str, doc: &Byml) -> Result<(), String> {
    stage_in(staged, project, None, path, doc)
}

/// Adds the data file `path`, changed to `doc`, to `staged`: inside `pack` (a RomFS path without ".zs") where given, as
/// one pack's copy of a file other packs hold too; else where the game finds it.
pub fn stage_in(staged: &mut ModBuilder, project: &Project, pack: Option<&str>, path: &str, doc: &Byml) -> Result<(), String> {
    let table = resource_size_table::path(&project.romfs).ok_or("the resource size table was not found")?;
    let sizes = super::bcett::base(staged, project, &table).ok_or_else(|| format!("{table} not found"))?;
    let mut sizes = resource_size_table::ResourceSizeTable::parse(&sizes)?;
    let source = byml::write(doc);
    let file = game_path(path);
    let loose = pack.is_none()
        && (super::bcett::base(staged, project, &format!("{file}.zs")).is_some() || super::bcett::base(staged, project, file).is_some());
    if loose {
        staged.set(format!("romfs/{file}.zs"), compress(&source, FILE_DICTIONARY)?);
        // The file and some room; never less than the game gives it.
        let size = source.len() as u32 + 0x1000;
        sizes.set(file, sizes.get(file).map_or(size, |now| now.max(size)));
    } else {
        let pack = match pack {
            Some(p) => p.to_string(),
            None => super::pack_catalog::pack_of(file).ok_or_else(|| format!("{file}: in no pack read yet"))?,
        };
        let pack_zs = format!("{pack}.zs");
        let was = super::bcett::base(staged, project, &pack_zs).ok_or_else(|| format!("{pack_zs} not found"))?;
        let now = crate::profile::libs::sarc_writer::with_file(&was, file, &source).map_err(|e| format!("{e} ({pack})"))?;
        staged.set(format!("romfs/{pack_zs}"), compress(&now, PACK_DICTIONARY)?);
        // The room the game gives the pack, grown as much as the pack grew.
        if let Some(given) = sizes.get(&pack) {
            sizes.set(&pack, given + now.len().saturating_sub(was.len()) as u32);
        }
        staged.set_source(&pack_zs, now);
    }
    staged.set_source(path, source);
    // Without a dictionary, as the game ships it: it reads the table before it has loaded its dictionaries.
    let sizes = sizes.write();
    staged.set(format!("romfs/{}.zs", game_path(&table)), zs_dic::compress(&sizes, zs_dic::LEVEL)?);
    staged.set_source(&table, sizes);
    Ok(())
}
