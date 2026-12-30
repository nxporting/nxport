// Map files (bcett: the placement BYML) as the editor opens, edits and saves them. They are edited from their source,
// the BYML as the game loads it, and baked for the game when staged: compressed with the dictionary the game reads map
// files with, and the file's size put in the resource size table, so the game makes room for it.

use crate::profile::libs::byaml::byml::{self, Byml};
use crate::profile::engines::modulesystem::ares::{file_to_edit, resource_size_table, zs_dic::ZsDic};
use crate::profile::libs::sead::resource::archive_writer;
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};

/// Where a version keeps its map files.
pub enum Storage {
    /// Each its own file, compressed with the dictionary map files are compressed with.
    Loose,
    /// In its scene's pack (path before and after the scene's name), compressed without a dictionary.
    ScenePack(&'static str, &'static str),
}

pub static STORAGE: crate::profile::given::Given<Storage> = crate::profile::given::Given::new();

/// The scene whose map file `file` (without ".zs") is: Banc/<scene>.bcett.byml.
pub fn scene_of(file: &str) -> Option<&str> {
    file.strip_prefix("Banc/")?.strip_suffix(".bcett.byml")
}

/// A map file (RomFS path) as an edit starts from it. On the game's main thread.
pub fn open(staged: &ModBuilder, project: &Project, path: &str) -> Result<Byml, String> {
    let source = file_to_edit(staged, project, path).ok_or_else(|| format!("{path} not found"))?;
    byml::parse(&source)
}

/// The game's own map file `path` (without ".zs"), as shipped, whatever mods put in its place. None: it has none.
pub fn shipped(romfs: &std::path::Path, path: &str) -> Result<Option<Byml>, String> {
    let zs = ZsDic::of(romfs)?;
    from(path, &|p| zs.shipped(p))
}

/// The map file `path` out of the files `read` gives (RomFS paths, not compressed): its own, else in its scene's pack.
pub fn from(path: &str, read: &dyn Fn(&str) -> Result<Option<Vec<u8>>, String>) -> Result<Option<Byml>, String> {
    match STORAGE.get().unwrap_or(&Storage::Loose) {
        Storage::Loose => read(path)?.map(|source| byml::parse(&source)).transpose(),
        &Storage::ScenePack(before, after) => {
            let scene = scene_of(path).ok_or_else(|| format!("{path} is no scene's map file"))?;
            let pack = format!("{before}{scene}{after}");
            let Some(archive) = read(&pack)? else { return Ok(None) };
            let source = archive_writer::file(&archive, path).map_err(|e| format!("{pack}: {e}"))?;
            source.map(|source| byml::parse(&source)).transpose()
        }
    }
}

/// Adds the map file `path`, changed to `doc`, to `staged`, with its size in the resource size table. On the game's main
/// thread.
pub fn stage(staged: &mut ModBuilder, project: &Project, path: &str, doc: &Byml) -> Result<(), String> {
    let mut sizes = resource_size_table::ModSizes::read(staged, project)?;
    let zs = ZsDic::of(&project.romfs)?;
    let source = byml::write(doc);
    let file = game_path(path);
    match STORAGE.get().unwrap_or(&Storage::Loose) {
        Storage::Loose => {
            staged.set(format!("romfs/{file}.zs"), zs.compress(file, &source)?);
            sizes.give(staged, file, source.len())?;
        }
        &Storage::ScenePack(before, after) => {
            // The scene's map file is Banc/<scene>.bcett.byml (the game loads "Banc/%s.byml" of "<scene>.bcett").
            let scene = scene_of(file).ok_or_else(|| format!("{file} is no scene's map file"))?;
            let pack = format!("{before}{scene}{after}");
            let pack_zs = format!("{pack}.zs");
            let was = file_to_edit(staged, project, &pack_zs).ok_or_else(|| format!("{pack_zs} not found"))?;
            let now = archive_writer::with_file(&was, file, &source).map_err(|e| format!("{e} ({pack})"))?;
            staged.set(format!("romfs/{pack_zs}"), zs.compress(&pack, &now)?);
            sizes.give(staged, &pack, now.len())?;
            staged.set_source(&pack_zs, now);
        }
    }
    staged.set_source(path, source);
    sizes.stage(staged)
}

/// Gives the running game the map files in `staged`, and the collision files of their sections, for when it loads them again:
/// an area come back to is as saved. `allow` has the game make room for a file of a size (the game's table of them is read at
/// the start). Returns the files it did not.
pub fn show(project: &Project, staged: &ModBuilder, allow: &dyn Fn(&str, u32) -> bool) -> Vec<String> {
    let sizes = resource_size_table::path(&project.romfs).and_then(|t| resource_size_table::ResourceSizeTable::parse(&file_to_edit(staged, project, &t)?).ok());
    let dir = project.shown();
    let mut later = Vec::new();
    for path in staged.paths().filter(|p| p.ends_with(".bcett.byml.zs") || p.ends_with(".bphsc.zs")) {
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
