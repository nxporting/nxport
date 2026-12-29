// Static compound files (.bphsc): a map section's scenery collision, one Havok compound shape instance per entry. When
// entries with such collision move, the file is saved with their instances where they now are, so the section loads
// with its collision in place. Only the instances' transforms are taken from the running game: the game loads the file
// in place and changes other bytes of it while it runs.

use super::objects::{rotation_matrix, MapEntry, Transform};
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{resource_size_table, zs_dic, Handle};
use crate::profile::libs::hknp_compound_shape;
use crate::profile::libs::phive_static_compound::{section_files, StaticCompoundFile, StaticCompoundSet};
use crate::profile::libs::phive_static_compound_file::Bphsc;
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

/// The bytes of [addr, addr+len) in guest memory.
fn bytes(addr: u64, len: usize) -> Option<Vec<u8>> {
    crate::guest::memory::readable(addr, len as u64).then(|| {
        let mut v = vec![0u8; len];
        // SAFETY: checked readable.
        unsafe { std::ptr::copy_nonoverlapping(addr as *const u8, v.as_mut_ptr(), len) };
        v
    })
}

/// A static compound file (RomFS path, ".zs") as an edit starts from it: as the mod last made it, else the game's,
/// decompressed with `dictionary` (the resource system has the loaded file in place and does not hand it out again).
/// None unless its sections are where the file loaded at `at`, of `size` bytes, has them.
fn base_of(staged: &ModBuilder, project: &Project, path: &str, dictionary: &[u8], (at, size): (u64, usize)) -> Option<Vec<u8>> {
    project
        .saved_source(staged, path)
        .or_else(|| {
            let z = std::fs::read(project.romfs.join(path)).ok()?;
            zstd::bulk::Decompressor::with_dictionary(dictionary).ok()?.decompress(&z, size).ok()
        })
        .filter(|f| f.len() == size && Bphsc::head(f).is_some_and(|head| bytes(at, head.len()).as_deref() == Some(head)))
}

/// The static compound file `path` (RomFS, ".zs") as an edit starts from it (the mod's as last made, else the game's), and the
/// dictionary it is compressed with. None if there is none.
pub fn source(staged: &ModBuilder, project: &Project, path: &str) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
    let dictionary = dictionary()?;
    if let Some(file) = project.saved_source(staged, path) {
        return Ok(Some((file, dictionary)));
    }
    let Ok(z) = std::fs::read(project.romfs.join(path)) else { return Ok(None) };
    let size = zstd::zstd_safe::get_frame_content_size(&z).ok().flatten().ok_or_else(|| format!("{path}: its size is not known"))?;
    let file = zstd::bulk::Decompressor::with_dictionary(&dictionary).and_then(|mut d| d.decompress(&z, size as usize)).map_err(|e| format!("{path}: {e}"))?;
    Ok(Some((file, dictionary)))
}

fn dictionary() -> Result<Vec<u8>, String> {
    super::with(|b| b.file_in_archive(DICTIONARIES, DICTIONARY)).flatten().ok_or_else(|| format!("{DICTIONARY} not found in {DICTIONARIES}"))
}

/// A map entry the mod has moved: its hash, its map file entry, and where the mod had it and has it now.
pub struct Moved<'a> {
    pub hash: u64,
    pub entry: &'a MapEntry,
    pub from: Transform,
    pub to: Transform,
}

/// Adds to `staged` the static compound files of the entries `moved` whose collision is in one, with their instances
/// where the entries are now. On the game's main thread.
pub fn stage(staged: &mut ModBuilder, project: &Project, moved: &[Moved]) -> Result<(), String> {
    let Some(shape_at) = hknp_compound_shape::AT.get() else { return Ok(()) };
    // By set: its loaded file, the path the game loaded it from (".zs"), and the instance records to take over (address).
    let mut sets: BTreeMap<u64, ((u64, usize), String, Vec<u64>)> = BTreeMap::new();
    // Moves whose file the mod has made another size since the game loaded it: the file is edited as data.
    let mut later: Vec<&Moved> = Vec::new();
    // Entries with no set loaded: their collision, if they have any, is moved in their file.
    let mut unloaded = Vec::new();
    for m in moved {
        let hash = m.hash;
        // A PreActor names its collision only while its set is loaded.
        let live = super::live_edits::find(hash).and_then(|p| p.static_compound()).and_then(StaticCompoundSet::of);
        let Some((set, index)) = live else {
            unloaded.push(m);
            continue;
        };
        let file = set.loaded_file().ok_or_else(|| format!("the collision file of entry {hash:#x} was not found in memory"))?;
        let instances = set.entry_instances(index);
        let path = set.path().ok_or_else(|| format!("the game has no record of the file of entry {hash:#x}'s collision"))?;
        let path = format!("{path}.zs");
        if base_of(staged, project, &path, &dictionary()?, file).is_none() {
            later.push(m);
            continue;
        }
        let set = sets.entry(set.0).or_insert_with(|| (file, path, Vec::new()));
        for (shape, id) in instances {
            let r = shape.instance(id).ok_or_else(|| format!("entry {hash:#x}: instance {id} not found"))?;
            if r < file.0 || r + shape_at.instance_size > file.0 + file.1 as u64 {
                return Err(format!("entry {hash:#x}: its collision is not in its section's file"));
            }
            set.2.push(r);
        }
    }
    if sets.is_empty() && unloaded.is_empty() && later.is_empty() {
        return Ok(());
    }
    let dictionary = dictionary()?;
    for ((base, size), path, records) in sets.into_values() {
        let mut file = base_of(staged, project, &path, &dictionary, (base, size))
            .ok_or_else(|| format!("{path}: the file the game loaded is not the one the mod or the game has"))?;
        for r in records {
            let offset = (r - base) as usize;
            for (field, len) in [(shape_at.rotation, 16), (shape_at.translation, 12), (shape_at.scale, 12)] {
                let now = bytes(r + field, len).ok_or("an instance could not be read")?;
                let at = offset + field as usize;
                file[at..at + len].copy_from_slice(&now);
            }
        }
        put(staged, &path, file, &dictionary)?;
    }
    stage_unloaded(staged, project, &dictionary, &unloaded, &mut later)?;
    stage_moved_as_data(staged, project, &dictionary, &later)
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
fn carry(from: &Transform, to: &Transform) -> impl Fn(usize, &crate::profile::libs::hknp_compound_data::Instance) -> crate::profile::libs::hknp_compound_data::Instance {
    let (from, to) = ((from.position, rotation_matrix(from.rotation)), (to.position, rotation_matrix(to.rotation)));
    move |_, i| {
        let saved = hknp_compound_shape::InstanceTransform { rotation: i.rotation(), translation: i.translation(), scale: i.scale() };
        let t = crate::profile::engines::modulesystem::pre_actor::carried(&saved, from, to);
        let mut n = *i;
        n.set_place(t.rotation, t.translation, t.scale);
        n
    }
}

/// Moves whose entries are carried in the files as data: the instance the mod has, carried as the entry moved.
fn stage_moved_as_data(staged: &mut ModBuilder, project: &Project, _dictionary: &[u8], moved: &[&Moved]) -> Result<(), String> {
    if moved.is_empty() {
        return Ok(());
    }
    let mut files = Files::new(staged, project)?;
    let dictionary = files.dictionary.clone();
    for m in moved {
        let paths = candidates(&m.entry.file);
        let Some(path) = files.holding(&paths, m.hash)? else { continue };
        files.get(&path)?.expect("read").replace_placed(m.hash, carry(&m.from, &m.to))?;
        files.changed.push(path);
    }
    for (path, bytes) in files.finish().0 {
        let size = bytes.len();
        put(staged, &path, bytes, &dictionary)?;
        raise_room(staged, project, &path, size)?;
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
    let bytes = super::bcett::base(staged, project, &table).ok_or_else(|| format!("{table} not found"))?;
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

/// A loaded static compound file of the game's, held while staging.
struct Loaded {
    _handle: Handle,
    file: StaticCompoundFile,
}

/// The game's file `path` (RomFS, ".zs"), loaded by its resource system as the static compound manager loads it. None if
/// neither the game nor the mod has the file.
fn load(staged: &ModBuilder, project: &Project, path: &str) -> Result<Option<Loaded>, String> {
    if !project.romfs.join(path).is_file() && project.saved_source(staged, path).is_none() {
        return Ok(None);
    }
    let name = game_path(path);
    let handle = Handle::load(name).ok_or_else(|| format!("the game could not load {name}"))?;
    let file = StaticCompoundFile::of_resource(handle.resource()).ok_or_else(|| format!("{name} did not load as a static compound file"))?;
    Ok(Some(Loaded { _handle: handle, file }))
}

/// The collision of entries with no set loaded: each entry is looked up by its hash in its section's files, which the game
/// loads, and its instances found as a set would find them; each is carried as the entry moved, into the mod's file.
fn stage_unloaded<'a>(staged: &mut ModBuilder, project: &Project, dictionary: &[u8], moved: &[&'a Moved<'a>], later: &mut Vec<&'a Moved<'a>>) -> Result<(), String> {
    let Some(shape_at) = hknp_compound_shape::AT.get() else { return Ok(()) };
    let mut loaded: BTreeMap<String, Option<Loaded>> = BTreeMap::new();
    let mut by_file: BTreeMap<String, Vec<(&Moved, u64)>> = BTreeMap::new();
    for &m in moved {
        let candidates = candidates(&m.entry.file);
        if candidates.is_empty() {
            return Err(format!("entry {:#x}: the collision files of {} are not known", m.hash, m.entry.file));
        }
        for path in candidates {
            if !loaded.contains_key(&path) {
                let l = load(staged, project, &path)?;
                loaded.insert(path.clone(), l);
            }
            if let Some(index) = loaded[&path].as_ref().and_then(|l| l.file.entry_of(m.hash)) {
                by_file.entry(path).or_default().push((m, index));
                break;
            }
        }
        // In none of its section's files: the entry has no static collision.
    }
    for (path, entries) in by_file {
        let Some(Loaded { file, .. }) = loaded[&path].as_ref() else { continue };
        let (at, size) = file.loaded_file().ok_or_else(|| format!("{path} is not in memory"))?;
        let Some(mut out) = base_of(staged, project, &path, dictionary, (at, size)) else {
            later.extend(entries.iter().map(|(m, _)| *m));
            continue;
        };
        let mut moves = Vec::new();
        for (m, index) in entries {
            let instances = file.entry_instances(index);
            let records = file.record_count(index).unwrap_or(0);
            if instances.len() as u32 != records {
                return Err(format!("entry {:#x}: {} of its {records} collision instances found in {path}", m.hash, instances.len()));
            }
            let from = (m.from.position, rotation_matrix(m.from.rotation));
            let to = (m.to.position, rotation_matrix(m.to.rotation));
            for (shape, id) in instances {
                let r = shape.instance(id).ok_or_else(|| format!("entry {:#x}: instance {id} not found", m.hash))?;
                if r < at || r + shape_at.instance_size > at + size as u64 {
                    return Err(format!("entry {:#x}: its collision is not in {path}", m.hash));
                }
                let offset = (r - at) as usize;
                // The instance as the mod has it, which must be as loaded.
                for (field, len) in [(shape_at.rotation, 16), (shape_at.translation, 12), (shape_at.scale, 12)] {
                    let o = offset + field as usize;
                    if bytes(r + field, len).as_deref() != Some(&out[o..o + len]) {
                        return Err(format!("{path}: the game has another version of it loaded than the mod's"));
                    }
                }
                let saved = shape.instance_transform(id).ok_or("an instance could not be read")?;
                moves.push((shape, id, offset, crate::profile::engines::modulesystem::pre_actor::carried(&saved, from, to)));
            }
        }
        // A copy a set uses is the live collision: it moves with the game's update. The file keeps its own layout (the
        // update rebuilds the bounding tree in memory of its own): only the instances' transforms go into it.
        let in_use = StaticCompoundSet::of_file(*file).is_some();
        for (shape, id, offset, t) in &moves {
            for (field, v) in [(shape_at.rotation, &t.rotation[..]), (shape_at.translation, &t.translation[..]), (shape_at.scale, &t.scale[..])] {
                for (k, x) in v.iter().enumerate() {
                    let o = offset + field as usize + k * 4;
                    out[o..o + 4].copy_from_slice(&x.to_le_bytes());
                }
            }
            if in_use {
                shape.update_instance(*id, t);
            }
        }
        put(staged, &path, out, dictionary)?;
    }
    Ok(())
}

/// Gives the running game the static compound files in `staged`, for when it loads a section again: its collision comes
/// back where it was saved. They keep the size the game made room for.
pub fn show(project: &Project, staged: &ModBuilder) {
    let Some(dir) = project.shown() else { return };
    for path in staged.paths().filter(|p| p.ends_with(".bphsc.zs")) {
        let (Some(bytes), to) = (staged.get(path), dir.join(path)) else { continue };
        // In one step: the game may be loading it.
        let new = to.with_extension("new");
        let _ = to.parent().map(std::fs::create_dir_all);
        if std::fs::write(&new, bytes).is_ok() {
            let _ = std::fs::rename(&new, &to);
        }
    }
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
