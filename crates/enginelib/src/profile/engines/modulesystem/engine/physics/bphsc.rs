// Static compound files (.bphsc): a map section's scenery collision, one Havok compound shape instance per entry. The files
// of a mod's map have the collision of the entries it moved, removed and added where they now are, so a section loads with
// its collision in place.

use crate::profile::engines::modulesystem::engine::banc::banc_module::MapEntry;
use crate::profile::libs::sead::transform::{rotation_matrix, Transform};
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{resource_size_table, zs_dic};
use crate::profile::libs::hknp::compound_shape;
use crate::profile::libs::phive::static_compound::{section_files, StaticCompoundSet};
use crate::profile::libs::phive::static_compound_file::Bphsc;
use std::collections::BTreeMap;

/// The game's dictionaries, and the one its static compound files are compressed with.
const DICTIONARIES: &str = "Pack/ZsDic.pack";
const DICTIONARY: &str = "zs.zsdic";

/// The files a map file may have its collision in (RomFS paths, ".zs"), as the loader names them: for a section of a field,
/// by the field, the section's letter and number, and a quarter of it in each direction; for any other map (a dungeon), the
/// one of its name. Used for entries with no set loaded: the game has no record of the file then.
fn candidates(map_file: &str) -> Vec<String> {
    // Banc/<field>/<section>_<Static|Dynamic>.bcett.byml, Banc/<folders>/<map>_<Static|Dynamic>.bcett.byml
    let Some((folder, name)) = map_file.trim_start_matches('/').strip_prefix("Banc/").and_then(|p| p.rsplit_once('/')) else { return Vec::new() };
    let stem = name.split('.').next().unwrap_or(name);
    let Some(map) = stem.strip_suffix("_Static").or_else(|| stem.strip_suffix("_Dynamic")) else { return Vec::new() };
    let section = map.split_once('-').is_some_and(|(letter, number)| {
        letter.len() == 1 && letter.as_bytes()[0].is_ascii_uppercase() && !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
    });
    if !section {
        return vec![format!("Phive/StaticCompoundBody/{folder}/{map}.Nin_NX_NVN.bphsc.zs")];
    }
    (0..4)
        .flat_map(|x| (0..4).map(move |z| (x, z)))
        .map(|(x, z)| format!("Phive/StaticCompoundBody/{folder}/{folder}_{map}_X{x}_Z{z}.Nin_NX_NVN.bphsc.zs"))
        .collect()
}

/// The static compound file `path` (RomFS, ".zs") as an edit starts from it (the mod's as last made, else the game's), and the
/// dictionary it is compressed with. None if there is none.
pub fn source(staged: &ModBuilder, project: &Project, path: &str) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
    let dictionary = dictionary()?;
    if let Some(file) = project.saved_source(staged, path) {
        return Ok(Some((file, dictionary)));
    }
    Ok(shipped_in(&project.romfs, path, &dictionary)?.map(|file| (file, dictionary)))
}

/// The static compound file `path` (RomFS, ".zs") as the game ships it, whatever mods change. None if it has none.
pub fn shipped(path: &str) -> Result<Option<Vec<u8>>, String> {
    shipped_in(crate::game::romfs(), path, &dictionary()?)
}

fn shipped_in(romfs: &std::path::Path, path: &str, dictionary: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let Ok(z) = std::fs::read(romfs.join(path)) else { return Ok(None) };
    let size = zstd::zstd_safe::get_frame_content_size(&z).ok().flatten().ok_or_else(|| format!("{path}: its size is not known"))?;
    let file = zstd::bulk::Decompressor::with_dictionary(dictionary).and_then(|mut d| d.decompress(&z, size as usize)).map_err(|e| format!("{path}: {e}"))?;
    Ok(Some(file))
}

fn dictionary() -> Result<Vec<u8>, String> {
    crate::profile::engines::modulesystem::editor::with(|b| b.file_in_archive(DICTIONARIES, DICTIONARY)).flatten().ok_or_else(|| format!("{DICTIONARY} not found in {DICTIONARIES}"))
}

/// A map entry the mod has moved: its hash, its map file entry, and where the mod had it and has it now.
pub struct Moved<'a> {
    pub hash: u64,
    pub entry: &'a MapEntry,
    pub from: Transform,
    pub to: Transform,
}

/// The compressed file and what it is made from, into `staged`.
pub fn put(staged: &mut ModBuilder, path: &str, file: Vec<u8>, dictionary: &[u8]) -> Result<(), String> {
    staged.set(format!("romfs/{}.zs", game_path(path)), zs_dic::compress_with_dict(&file, dictionary, zs_dic::LEVEL)?);
    staged.set_source(path, file);
    Ok(())
}

/// A map entry the mod has taken out.
pub struct Removed<'a> {
    pub hash: u64,
    pub entry: &'a MapEntry,
}

/// A map entry the mod added: an entry that has the collision wanted (`templates`, tried in order, with where each is
/// placed in the file), the place of the new one, and the second hash the file keeps beside the hash (the template's if None).
pub struct Added<'a> {
    pub hash: u64,
    pub entry: &'a MapEntry,
    pub templates: Vec<(u64, Transform)>,
    pub to: Transform,
    pub second_hash: Option<u32>,
}

/// The collision files of `map_file` as data, each read once from what the mod has made of it, else the game's.
struct Files<'a> {
    staged: &'a ModBuilder,
    project: &'a Project,
    dictionary: Vec<u8>,
    read: BTreeMap<String, Option<Bphsc>>,
    changed: Vec<String>,
}

impl<'a> Files<'a> {
    fn new(staged: &'a ModBuilder, project: &'a Project) -> Result<Self, String> {
        Ok(Files { staged, project, dictionary: dictionary()?, read: BTreeMap::new(), changed: Vec::new() })
    }

    fn get(&mut self, path: &str) -> Result<Option<&mut Bphsc>, String> {
        if !self.read.contains_key(path) {
            let file = match source(self.staged, self.project, path)? {
                Some((bytes, _)) => Some(Bphsc::parse(&bytes).map_err(|e| format!("{path}: {e}"))?),
                None => None,
            };
            self.read.insert(path.to_string(), file);
        }
        Ok(self.read.get_mut(path).and_then(Option::as_mut))
    }

    /// The first of `paths` that has an entry of `hash` with collision.
    fn holding(&mut self, paths: &[String], hash: u64) -> Result<Option<String>, String> {
        for path in paths {
            let Some(file) = self.get(path)? else { continue };
            if let Some(e) = file.entry_of(hash)? {
                if !file.placed(e)?.is_empty() {
                    return Ok(Some(path.clone()));
                }
            }
        }
        Ok(None)
    }

    /// The files that changed, written, and the dictionary they are compressed with.
    fn finish(mut self) -> (Vec<(String, Vec<u8>)>, Vec<u8>) {
        self.changed.sort();
        self.changed.dedup();
        let out = self.changed.iter().map(|p| (p.clone(), self.read[p].as_ref().expect("changed").write())).collect();
        (out, self.dictionary)
    }
}

/// An instance carried with its entry as the entry's place went from `from` to `to`.
fn carry(from: &Transform, to: &Transform) -> impl Fn(usize, &crate::profile::libs::hknp::compound_data::Instance) -> crate::profile::libs::hknp::compound_data::Instance {
    let (from, to) = ((from.position, rotation_matrix(from.rotation)), (to.position, rotation_matrix(to.rotation)));
    move |_, i| {
        let saved = compound_shape::InstanceTransform { rotation: i.rotation(), translation: i.translation(), scale: i.scale() };
        let t = crate::profile::engines::modulesystem::engine::banc::pre_actor::carried(&saved, from, to);
        let mut n = *i;
        n.set_place(t.rotation, t.translation, t.scale);
        n
    }
}

/// Adds to `staged` the static compound files of the entries `moved` whose collision is in one, with their instances carried
/// as the entries moved. On the game's main thread.
pub fn stage(staged: &mut ModBuilder, project: &Project, moved: &[Moved]) -> Result<(), String> {
    if moved.is_empty() {
        return Ok(());
    }
    let mut files = Files::new(staged, project)?;
    for m in moved {
        // In none of its section's files: the entry has no static collision.
        let Some(path) = files.holding(&candidates(&m.entry.file), m.hash)? else { continue };
        let file = files.get(&path)?.expect("read");
        file.replace_placed(m.hash, carry(&m.from, &m.to))?;
        // An entry that is loaded was moved with its collision; of another the section can be loaded all the same.
        if crate::profile::engines::modulesystem::editor::live_edits::find(m.hash).is_none() {
            move_loaded(&path, file, m.hash)?;
        }
        files.changed.push(path);
    }
    let (files, dictionary) = files.finish();
    for (path, bytes) in files {
        let size = bytes.len();
        put(staged, &path, bytes, &dictionary)?;
        raise_room(staged, project, &path, size)?;
    }
    Ok(())
}

/// Moves the collision of entry `hash` in the set the game has loaded from `path`, if it has one, to where `file` has it.
fn move_loaded(path: &str, file: &Bphsc, hash: u64) -> Result<(), String> {
    let name = path.trim_end_matches(".zs");
    let Some((set, _)) = StaticCompoundSet::all().into_iter().find(|(set, _)| set.path().as_deref() == Some(name)) else { return Ok(()) };
    let (Some(entry), Some(index)) = (file.entry_of(hash)?, set.file().and_then(|f| f.entry_of(hash))) else { return Ok(()) };
    let (placed, live) = (file.placed(entry)?, set.entry_instances(index));
    if placed.len() != live.len() {
        return Err(format!("entry {hash:#x}: the game has another version of {name} loaded than the mod's"));
    }
    for (p, (shape, id)) in placed.iter().zip(live) {
        let i = file.compound(p.body)?.instance(p.id);
        shape.update_instance(id, &compound_shape::InstanceTransform { rotation: i.rotation(), translation: i.translation(), scale: i.scale() });
    }
    Ok(())
}

/// Takes the collision of entries removed from their map files out of the section's collision file, and puts that of entries
/// added (a copy of an entry that has it, in the file of the section they are placed in) in. The game then loads the
/// section with them: nothing else makes bodies for them (saved_additions). Returns the added entries whose collision could
/// not be made, which keep the bodies made for them at load.
pub fn stage_changes(staged: &mut ModBuilder, project: &Project, removed: &[Removed], added: &[Added]) -> Result<Vec<u64>, String> {
    if removed.is_empty() && added.is_empty() {
        return Ok(Vec::new());
    }
    let mut files = Files::new(staged, project)?;
    for r in removed {
        let paths = candidates(&r.entry.file);
        if let Some(path) = files.holding(&paths, r.hash)? {
            files.get(&path)?.expect("read").remove_entry(r.hash)?;
            files.changed.push(path);
        }
    }
    let mut left = Vec::new();
    for a in added {
        let paths = candidates(&a.entry.file);
        let at = a.to.position;
        // The file of the section it is placed in, among the ones its map file has.
        let target = match paths.len() {
            1 => paths.clone(),
            _ => {
                let field = paths[0].split('/').nth(2).unwrap_or_default();
                let wanted = section_files(field, [at[0], at[2], at[0], at[2]]);
                paths.iter().filter(|p| wanted.contains(p)).cloned().collect()
            }
        };
        let mut done = false;
        for path in target {
            let Some(file) = files.get(&path)? else { continue };
            for (template, from) in &a.templates {
                let Some(e) = file.entry_of(*template)?.filter(|&e| file.placed(e).is_ok_and(|p| !p.is_empty())) else { continue };
                let second = a.second_hash.unwrap_or(file.entries()?[e].second_hash);
                file.copy_entry(*template, a.hash, second, carry(from, &a.to))?;
                done = true;
                break;
            }
            if done {
                files.changed.push(path);
                break;
            }
        }
        if !done {
            left.push(a.hash);
        }
    }
    let (out, dictionary) = files.finish();
    for (path, bytes) in out {
        let size = bytes.len();
        put(staged, &path, bytes, &dictionary)?;
        raise_room(staged, project, &path, size)?;
    }
    Ok(left)
}

/// Gives the file `path` (RomFS, ".zs") as much room beyond its size in the resource size table as the game gives its own, now
/// that it is `size` bytes: the game makes the buffer it loads a file into as large as the table says (keyed by the name without ".zs"),
/// and fails the load of a larger one. A file the table does not name is left as it is.
pub fn raise_room(staged: &mut ModBuilder, project: &Project, path: &str, size: usize) -> Result<(), String> {
    let key = path.trim_end_matches(".zs");
    let table = resource_size_table::path(&project.romfs).ok_or("the resource size table was not found")?;
    let bytes = crate::profile::engines::modulesystem::engine::banc::bcett::base(staged, project, &table).ok_or_else(|| format!("{table} not found"))?;
    let mut sizes = resource_size_table::ResourceSizeTable::parse(&bytes)?;
    let Some(have) = sizes.get(key) else { return Ok(()) };
    // From the game's own table: the mod's may have been raised before.
    let own = std::fs::read(project.romfs.join(&table)).and_then(|z| zstd::stream::decode_all(&z[..])).map_err(|e| format!("{table}: {e}"))?;
    let own = resource_size_table::ResourceSizeTable::parse(&own)?.get(key).unwrap_or(have);
    let game = std::fs::read(project.romfs.join(path)).map_err(|e| format!("{path}: {e}"))?;
    let game_size = zstd::zstd_safe::get_frame_content_size(&game).ok().flatten().ok_or_else(|| format!("{path}: its size is not known"))? as u32;
    let room = have.max((size as u32).saturating_add(own.saturating_sub(game_size)));
    if room == have {
        return Ok(());
    }
    sizes.set(key, room);
    let sizes = sizes.write();
    // Without a dictionary, as the game ships it: it reads the table before it has loaded its dictionaries.
    staged.set(format!("romfs/{}.zs", game_path(&table)), zs_dic::compress(&sizes, zs_dic::LEVEL)?);
    staged.set_source(&table, sizes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sections_collision_files() {
        let c = candidates("Banc/MainField/I-7_Static.bcett.byml");
        assert_eq!(c.len(), 16);
        assert!(c.contains(&"Phive/StaticCompoundBody/MainField/MainField_I-7_X1_Z0.Nin_NX_NVN.bphsc.zs".to_string()));
    }

    #[test]
    fn a_dungeons_collision_file() {
        for (map, file) in [
            ("Banc/SmallDungeon/Dungeon001_Dynamic.bcett.byml", "SmallDungeon/Dungeon001"),
            ("Banc/MainField/LargeDungeon/LargeDungeonWater_AllinArea_Static.bcett.byml.zs", "MainField/LargeDungeon/LargeDungeonWater_AllinArea"),
        ] {
            assert_eq!(candidates(map), [format!("Phive/StaticCompoundBody/{file}.Nin_NX_NVN.bphsc.zs")]);
        }
        assert!(candidates("Banc/Other.byml").is_empty());
    }
}
