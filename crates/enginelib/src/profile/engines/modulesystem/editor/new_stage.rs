// A stage saved under a new name: its scene pack written again with the scene's parameter file and map file renamed
// (the map file with the editor's changes), and a row for the stage in each of the engine's tables that name stages.
// The game finds a scene by name: "Pack/Scene/<name>.pack" holds "Scene/<name>.<parameter type>", whose startup map
// names the map file, and its tables (RSDB) have a row per scene.

use std::collections::BTreeMap;

use super::bcett::{self, Storage};
use super::byml::{self, Byml};
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{resource_size_table, zs_dic};
use crate::profile::given::Given;
use crate::profile::libs::sarc_writer;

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
}

pub static AT: Given<At> = Given::new();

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
    let (mut files, align) = sarc_writer::read(&was).map_err(|e| format!("{e} ({pack})"))?;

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
    let now = sarc_writer::write(&files, align);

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

    // Without a dictionary, as the game ships it: it reads the table before it has loaded its dictionaries.
    let sizes = sizes.write();
    out.set(format!("romfs/{}.zs", game_path(&table)), zs_dic::compress(&sizes, zs_dic::LEVEL)?);
    out.set_source(&table, sizes);
    Ok(())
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
