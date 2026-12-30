// A stage saved under a new name: its scene pack written again with the scene's parameter file and map file renamed
// (the map file with the editor's changes), and a row for the stage in each of the engine's tables that name stages.
// The game finds a scene by name: "Pack/Scene/<name>.pack" holds "Scene/<name>.<parameter type>", whose startup map
// names the map file, and its tables (RSDB) have a row per scene.

use std::collections::BTreeMap;

use crate::profile::engines::modulesystem::engine::banc::bcett::{self, Storage};
use crate::profile::libs::byaml::byml::{self, Byml};
use crate::horizon::fs::mod_writer::{self, game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{resource_size_table, zs_dic};
use crate::profile::given::Given;
use crate::profile::libs::sead::archive_writer;

/// A table with a row per stage (BYML array of dictionaries by `__RowId`).
pub struct Table {
    /// RomFS path, without ".zs".
    pub path: &'static str,
    /// Fields that are one more than the largest in the table in a stage's new row (its ids and its place in lists).
    pub numbered: &'static [&'static str],
}

/// Where a version keeps a scene's files, as data.
pub struct At {
    /// A scene's parameter file in its pack: path before and after the scene's name.
    pub scene_param: (&'static str, &'static str),
    /// In the parameter file: the dictionaries down to the string naming the map file.
    pub startup_map: &'static [&'static str],
    pub tables: &'static [Table],
    /// The tag table (RomFS path, without ".zs"): a row per file, by path, with a bit per tag; scenes are looked up in it
    /// by their parameter file, and a scene without a row has no tags.
    pub tags: Option<&'static str>,
}

pub static AT: Given<At> = Given::new();

/// The stages made here that the running game has: the rows of the table `table` in the mods loaded, whose scene pack is the
/// mod's and not the game's.
pub fn made_here(table: &str) -> Vec<String> {
    let Some(&Storage::ScenePack(before, after)) = bcett::STORAGE.get() else { return Vec::new() };
    let romfs = crate::game::romfs();
    let mut names = std::collections::BTreeSet::new();
    for (_, dir) in crate::horizon::fs::mods() {
        let Some(Ok(Byml::Array(rows))) = mod_writer::source_in(dir, table).map(|s| byml::parse(&s)) else { continue };
        for name in rows.iter().filter_map(|r| r.get(ROW_ID).and_then(Byml::as_str)) {
            let pack = format!("{before}{name}{after}.zs");
            if dir.join("romfs").join(&pack).is_file() && !romfs.join(&pack).is_file() {
                names.insert(name.to_string());
            }
        }
    }
    names.into_iter().collect()
}

const ROW_ID: &str = "__RowId";

/// Saves the stage `scene` as `name`: what the new stage needs is added to `out`. `edited` has the changes to its map
/// file (as the editor stages them); `out` only gets the new files. On the game's main thread.
pub fn stage(out: &mut ModBuilder, edited: &ModBuilder, project: &Project, scene: &str, name: &str) -> Result<(), String> {
    let at = AT.get().ok_or("this game has no stages to copy")?;
    let &Storage::ScenePack(before, after) = bcett::STORAGE.get().ok_or("this game keeps no map files in scene packs")? else {
        return Err("this game keeps no map files in scene packs".into());
    };
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!("'{name}' is no stage name (letters, digits and _)"));
    }
    let (pack, new_pack) = (format!("{before}{scene}{after}"), format!("{before}{name}{after}"));
    if bcett::base(edited, project, &format!("{new_pack}.zs")).is_some() {
        return Err(format!("a stage {name} exists already"));
    }
    let was = bcett::base(edited, project, &format!("{pack}.zs")).ok_or_else(|| format!("{pack}.zs not found"))?;
    let (mut files, align) = archive_writer::read(&was).map_err(|e| format!("{e} ({pack})"))?;

    // The map file and the parameter file, under the new name.
    let (banc, new_banc) = (format!("Banc/{scene}.bcett.byml"), format!("Banc/{name}.bcett.byml"));
    let (param, new_param) = (format!("{}{scene}{}", at.scene_param.0, at.scene_param.1), format!("{}{name}{}", at.scene_param.0, at.scene_param.1));
    let map = byml::write(&bcett::open(edited, project, &format!("{banc}.zs"))?);
    let mut renamed = Vec::new();
    for (old, new) in [(&banc, &new_banc), (&param, &new_param)] {
        let file = files.iter_mut().find(|f| &f.name == old).ok_or_else(|| format!("{old} is not in {pack}"))?;
        file.name = new.clone();
        renamed.push((old.clone(), new.clone()));
        if old == &banc {
            file.data = map.clone();
        } else {
            let mut doc = byml::parse(&file.data).map_err(|e| format!("{old}: {e}"))?;
            set_startup_map(&mut doc, at.startup_map, scene, name).ok_or_else(|| format!("{old} names no startup map"))?;
            file.data = byml::write(&doc);
        }
    }
    let now = archive_writer::write(&files, align);

    let table = resource_size_table::path(&project.romfs).ok_or("the resource size table was not found")?;
    let sizes = bcett::base(edited, project, &table).ok_or_else(|| format!("{table} not found"))?;
    let mut sizes = resource_size_table::ResourceSizeTable::parse(&sizes)?;
    // The room the game gives a pack and its files: the stage's own, and as much more as the pack grew.
    let room = sizes.get(&pack).map(|given| given + now.len().saturating_sub(was.len()) as u32);
    sizes.set(&new_pack, room.unwrap_or(now.len() as u32 + 0x1000));
    for (old, new) in &renamed {
        if let Some(size) = sizes.get(old) {
            sizes.set(new, size);
        }
    }
    let pack_zs = format!("{new_pack}.zs");
    out.set(format!("romfs/{pack_zs}"), zs_dic::compress(&now, zs_dic::LEVEL)?);
    out.set_source(&pack_zs, now);
    out.set_source(&new_banc, map);

    for t in at.tables {
        let Some(source) = bcett::base(edited, project, &format!("{}.zs", t.path)) else { continue };
        let Byml::Array(mut rows) = byml::parse(&source).map_err(|e| format!("{}: {e}", t.path))? else {
            return Err(format!("{} is not a list of rows", t.path));
        };
        let Some(row) = rows.iter().find(|r| r.get(ROW_ID).and_then(Byml::as_str) == Some(scene)) else { continue };
        let mut row = row.as_dict().ok_or_else(|| format!("{}: a row is no dictionary", t.path))?.clone();
        row.insert(ROW_ID.to_string(), Byml::String(name.to_string()));
        for field in t.numbered {
            let next = rows.iter().filter_map(|r| match r.get(field) { Some(Byml::I32(v)) => Some(*v), _ => None }).max().map_or(0, |v| v + 1);
            row.insert(field.to_string(), Byml::I32(next));
        }
        // In the order the table keeps: by name.
        let at_name = rows.partition_point(|r| r.get(ROW_ID).and_then(Byml::as_str).is_some_and(|n| n < name));
        rows.insert(at_name, Byml::Dict(row));
        let data = byml::write(&Byml::Array(rows));
        let file = game_path(t.path);
        let size = data.len() as u32 + 0x1000;
        sizes.set(file, sizes.get(file).map_or(size, |now| now.max(size)));
        out.set(format!("romfs/{file}.zs"), zs_dic::compress(&data, zs_dic::LEVEL)?);
        out.set_source(t.path, data);
    }

    if let Some(path) = at.tags {
        let Some(source) = bcett::base(edited, project, &format!("{path}.zs")) else { return Err(format!("{path} not found")) };
        let data = tag_row(&source, scene, name).map_err(|e| format!("{path}: {e}"))?;
        let file = game_path(path);
        let size = data.len() as u32 + 0x1000;
        sizes.set(file, sizes.get(file).map_or(size, |now| now.max(size)));
        out.set(format!("romfs/{file}.zs"), zs_dic::compress(&data, zs_dic::LEVEL)?);
        out.set_source(path, data);
    }

    // Without a dictionary, as the game ships it: it reads the table before it has loaded its dictionaries.
    let sizes = sizes.write();
    out.set(format!("romfs/{}.zs", game_path(&table)), zs_dic::compress(&sizes, zs_dic::LEVEL)?);
    out.set_source(&table, sizes);
    Ok(())
}

/// The tag table with a row for the stage `name` that has the tags of `scene`'s. Rows are the path list's entries (directory,
/// name, extension), sorted; the bit table has the tags of each row in turn, and the rank table for each tag the
/// number of rows with it up to and including each 32 rows.
fn tag_row(source: &[u8], scene: &str, name: &str) -> Result<Vec<u8>, String> {
    let Byml::Dict(mut doc) = byml::parse(source)? else { return Err("is no dictionary".into()) };
    let list = |doc: &BTreeMap<String, Byml>, key: &str| -> Result<Vec<Byml>, String> {
        doc.get(key).and_then(Byml::as_array).map(<[Byml]>::to_vec).ok_or_else(|| format!("has no {key}"))
    };
    let blob = |doc: &BTreeMap<String, Byml>, key: &str| match doc.get(key) {
        Some(Byml::Binary(b)) => Ok(b.clone()),
        _ => Err(format!("has no {key}")),
    };
    let (paths, tags, bits) = (list(&doc, "PathList")?, list(&doc, "TagList")?.len(), blob(&doc, "BitTable")?);
    let text = |i: usize| paths[i].as_str().unwrap_or("").to_string();
    let mut rows: Vec<[String; 3]> = (0..paths.len() / 3).map(|r| [text(3 * r), text(3 * r + 1), text(3 * r + 2)]).collect();
    if bits.len() != (rows.len() * tags).div_ceil(8) {
        return Err("has a bit table of another size than its rows and tags".into());
    }
    let was = rows.iter().position(|r| r[1] == scene).ok_or_else(|| format!("has no row for {scene}"))?;
    if rows.iter().any(|r| r[1] == name && r[0] == rows[was][0] && r[2] == rows[was][2]) {
        return Err(format!("has a row for {name}"));
    }
    let bit = |row: usize, tag: usize| bits[(row * tags + tag) / 8] >> ((row * tags + tag) % 8) & 1 != 0;
    let mut table: Vec<Vec<bool>> = (0..rows.len()).map(|r| (0..tags).map(|t| bit(r, t)).collect()).collect();
    let mut new = rows[was].clone();
    new[1] = name.to_string();
    let at = rows.partition_point(|r| *r < new);
    table.insert(at, table[was].clone());
    rows.insert(at, new);

    let mut bits = vec![0u8; (rows.len() * tags).div_ceil(8)];
    for (r, row) in table.iter().enumerate() {
        for (t, _) in row.iter().enumerate().filter(|(_, on)| **on) {
            bits[(r * tags + t) / 8] |= 1 << ((r * tags + t) % 8);
        }
    }
    let words = rows.len().div_ceil(32);
    let mut ranks = Vec::with_capacity(tags * words * 4);
    for t in 0..tags {
        let mut count = 0u32;
        for w in 0..words {
            count += (w * 32..rows.len().min(w * 32 + 32)).filter(|&r| table[r][t]).count() as u32;
            ranks.extend_from_slice(&count.to_le_bytes());
        }
    }
    doc.insert("PathList".into(), Byml::Array(rows.into_iter().flatten().map(Byml::String).collect()));
    doc.insert("BitTable".into(), Byml::Binary(bits));
    doc.insert("RankTable".into(), Byml::Binary(ranks));
    Ok(byml::write(&Byml::Dict(doc)))
}

/// The string at `path` in `doc` with the scene's name in it made the new stage's.
fn set_startup_map(doc: &mut Byml, path: &[&str], scene: &str, name: &str) -> Option<()> {
    let mut node = doc;
    for key in path {
        node = match node {
            Byml::Dict(m) => m.get_mut(*key)?,
            _ => return None,
        };
    }
    let Byml::String(text) = node else { return None };
    *text = text.replace(scene, name);
    Some(())
}

/// The stage the map files of the editor's entries belong to; None if there is not exactly one.
pub fn scene_of_files<'a>(files: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let scenes: BTreeMap<&str, ()> = files.into_iter().filter_map(bcett::scene_of).map(|s| (s, ())).collect();
    (scenes.len() == 1).then(|| scenes.keys().next().unwrap().to_string())
}
