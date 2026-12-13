// Map files (bcett: the placement BYML) as the editor opens, edits and saves them. They are edited from their source,
// the BYML as the game loads it, and baked for the game when staged: compressed with the dictionary the game reads map
// files with, and the file's size put in the resource size table, so the game makes room for it.

use super::backend;
use super::byml::{self, Byml};
use crate::profile::engines::modulesystem::ares::{resource_size_table, zs_dic};
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};

/// The game's dictionaries, and the one its map files are compressed with.
const DICTIONARIES: &str = "Pack/ZsDic.pack";
const DICTIONARY: &str = "bcett.byml.zsdic";

/// A file of the game's (RomFS path, ".zs" or not) as an edit starts from it: as the mod last made it, else as the game
/// loads it (a mod's, else its own). The game's load is on its main thread.
fn base(staged: &ModBuilder, project: &Project, path: &str) -> Option<Vec<u8>> {
    project.saved_source(staged, path).or_else(|| backend::with(|b| b.file(game_path(path))).flatten())
}

/// A map file (RomFS path) as an edit starts from it. On the game's main thread.
pub fn open(staged: &ModBuilder, project: &Project, path: &str) -> Result<Byml, String> {
    let source = base(staged, project, path).ok_or_else(|| format!("{path} not found"))?;
    byml::parse(&source)
}

/// Adds the map file `path`, changed to `doc`, to `staged`, with its size in the resource size table. On the game's main
/// thread.
pub fn stage(staged: &mut ModBuilder, project: &Project, path: &str, doc: &Byml) -> Result<(), String> {
    let dictionary = backend::with(|b| b.file_in_archive(DICTIONARIES, DICTIONARY))
        .flatten()
        .ok_or_else(|| format!("{DICTIONARY} not found in {DICTIONARIES}"))?;
    let table = resource_size_table::path(&project.romfs).ok_or("the resource size table was not found")?;
    let sizes = base(staged, project, &table).ok_or_else(|| format!("{table} not found"))?;
    let mut sizes = resource_size_table::ResourceSizeTable::parse(&sizes)?;
    let source = byml::write(doc);
    staged.set(format!("romfs/{}.zs", game_path(path)), zs_dic::compress_with_dict(&source, &dictionary, zs_dic::LEVEL)?);
    // The file and some room; never less than the game gives it.
    let size = source.len() as u32 + 0x1000;
    let file = game_path(path);
    sizes.set(file, sizes.get(file).map_or(size, |now| now.max(size)));
    staged.set_source(path, source);
    // Without a dictionary, as the game ships it: it reads the table before it has loaded its dictionaries.
    let sizes = sizes.write();
    staged.set(format!("romfs/{}.zs", game_path(&table)), zs_dic::compress(&sizes, zs_dic::LEVEL)?);
    staged.set_source(&table, sizes);
    Ok(())
}

/// Gives the running game the map files in `staged`, for when it loads them again: an area come back to is as saved. `allow`
/// has the game make room for a file of a size (the game's table of them is read at the start). Returns the files it
/// did not.
pub fn show(project: &Project, staged: &ModBuilder, allow: &dyn Fn(&str, u32) -> bool) -> Vec<String> {
    let sizes = resource_size_table::path(&project.romfs).and_then(|t| resource_size_table::ResourceSizeTable::parse(staged.source(&t)?).ok());
    let dir = project.shown();
    let mut later = Vec::new();
    for path in staged.paths().filter(|p| p.ends_with(".bcett.byml.zs")) {
        let file = game_path(path.strip_prefix("romfs/").unwrap_or(path));
        let shown = || -> Option<()> {
            if !allow(file, sizes.as_ref()?.get(file)?) {
                return None;
            }
            // In one step: the game may be loading it.
            let to = dir.as_ref()?.join(path);
            let new = to.with_extension("new");
            std::fs::create_dir_all(to.parent()?).ok()?;
            std::fs::write(&new, staged.get(path)?).ok()?;
            std::fs::rename(&new, &to).ok()
        };
        if shown().is_none() {
            later.push(file.to_string());
        }
    }
    later
}
