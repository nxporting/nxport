// What the mod being edited changes compared with the game as shipped (its RomFS without any mod), whether it was saved
// now or in an earlier session, and how to revert one change. Map files are compared entry by entry (and their Rails
// sections rail by rail); the mod's other files are listed by path. A revert is staged and saved like any other edit.

use std::collections::{BTreeMap, BTreeSet};

use crate::profile::engines::modulesystem::engine::banc::bcett::{self, Storage};
use crate::profile::libs::byaml::byml::{self, Byml};
use crate::profile::engines::modulesystem::editor::document::{remove_entry, NOT_FIELDS};
use crate::profile::engines::modulesystem::engine::banc::banc_module::MapEntry;
use crate::profile::libs::sead::transform::Transform;
use crate::profile::engines::modulesystem::engine::banc::rails;
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{resource_size_table, zs_dic};
use crate::profile::libs::sead::archive_writer;

#[derive(Clone, Debug, PartialEq)]
pub enum RailChange {
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// Its Translate, Rotate or Scale.
    Moved,
    Added,
    Removed,
    /// Fields other than its place and name, by name.
    Changed(Vec<String>),
    /// A rail of the map file's Rails section (the change's hash is the rail's).
    Rail(RailChange),
    /// A section of the map file other than its entries and rails (the change's hash is 0).
    Section(String),
}

/// One change to a map file's entry, compared with the same file as shipped.
#[derive(Clone, Debug)]
pub struct EntryChange {
    /// The map file, as the game loads it (RomFS path without ".zs").
    pub file: String,
    pub hash: u64,
    /// The entry's actor type (Gyaml); a rail's or a section's name.
    pub label: String,
    pub what: What,
    /// The entry (rail, section) as shipped, None if it is new.
    pub before: Option<Byml>,
    /// And as the mod has it, None if the mod removed it.
    pub after: Option<Byml>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A map file that cannot be compared (see the note).
    Map,
    Terrain,
    Collision,
    Pack,
    /// The resource size table, and the game's tables of rows.
    Table,
    Exefs,
    /// Any other file of the game's the mod has its own of.
    Replaced,
}

/// A file of the mod that is not a map file compared entry by entry.
#[derive(Clone, Debug)]
pub struct FileChange {
    /// Relative to the mod's folder.
    pub path: String,
    pub kind: Kind,
    /// Written only as a consequence of other changes (collision of moved entries, the size table, a scene's pack with its
    /// map file): to be folded away, reverted through its cause.
    pub consequence: bool,
    /// Why it is not compared, if it is not.
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Changes {
    pub entries: Vec<EntryChange>,
    pub files: Vec<FileChange>,
    /// What would not work.
    pub problems: Vec<crate::profile::engines::modulesystem::editor::changes::mod_problems::Problem>,
}

/// What the mod at `project` changes. Reads files only; on any thread.
pub fn read(project: &Project) -> Result<Changes, String> {
    read_with(project, &ModBuilder::default(), &|path| shipped(&project.romfs, path))
}

/// The mod with `staged` in it, against the shipped map file `shipped` gives for a path (RomFS, without ".zs"; None if the
/// game has no such file).
pub fn read_with(project: &Project, staged: &ModBuilder, shipped: &dyn Fn(&str) -> Result<Option<Byml>, String>) -> Result<Changes, String> {
    let paths = project.mod_paths(staged);
    let maps = map_files(&paths);
    let mut changes = Changes::default();
    let mut docs: BTreeMap<String, (Option<Byml>, Byml)> = BTreeMap::new();
    for file in &maps {
        let doc = mine(project, staged, file).and_then(|m| Ok((m, shipped(file)?)));
        match doc {
            Ok((Some(mine), shipped)) => {
                docs.insert(file.clone(), (shipped, mine));
            }
            Ok((None, _)) => changes.files.push(FileChange { path: format!("romfs/{file}.zs"), kind: Kind::Map, consequence: false, note: Some("the mod has no readable copy of it".into()) }),
            Err(e) => changes.files.push(FileChange { path: format!("romfs/{file}.zs"), kind: Kind::Map, consequence: false, note: Some(e) }),
        }
    }
    for (file, (shipped, mine)) in &docs {
        let removed = removed_in_area(file, &docs);
        changes.entries.extend(diff(file, shipped.as_ref(), mine, &removed));
    }
    changes.problems = crate::profile::engines::modulesystem::editor::changes::mod_problems::of_maps(&docs, &|file| shipped(file).ok().flatten());
    let others: Vec<_> = crate::horizon::fs::mods().iter().filter(|(_, dir)| project.dir.as_ref() != Some(dir)).cloned().collect();
    changes.problems.extend(crate::profile::engines::modulesystem::editor::changes::mod_problems::of_other_mods(&paths, &others));
    let table = resource_size_table::path(&project.romfs);
    for path in &paths {
        if let Some((kind, consequence)) = classify(path, table.as_deref(), &maps) {
            changes.files.push(FileChange { path: path.clone(), kind, consequence, note: None });
        }
    }
    Ok(changes)
}

/// How the mod's file `path` is listed, None if it is a map file (compared entry by entry) or the source of a file.
fn classify(path: &str, table: Option<&str>, maps: &BTreeSet<String>) -> Option<(Kind, bool)> {
    if path.starts_with("source/") {
        return None;
    }
    let Some(rest) = path.strip_prefix("romfs/") else {
        return Some(if path.starts_with("exefs/") { (Kind::Exefs, false) } else { (Kind::Replaced, false) });
    };
    let game = game_path(rest);
    if is_map(game) {
        return None;
    }
    if table == Some(rest) || crate::profile::engines::modulesystem::editor::new_stage::AT.get().is_some_and(|at| at.tables.iter().map(|t| t.path).chain(at.tags).any(|t| t == game)) {
        return Some((Kind::Table, true));
    }
    if game.ends_with(".bphsc") {
        return Some((Kind::Collision, true));
    }
    if game.starts_with("TerrainArc/") {
        return Some((Kind::Terrain, false));
    }
    if let Some(&Storage::ScenePack(before, after)) = bcett::STORAGE.get() {
        if let Some(scene) = game.strip_prefix(before).and_then(|g| g.strip_suffix(after)) {
            return Some((Kind::Pack, maps.contains(&format!("Banc/{scene}.bcett.byml"))));
        }
    }
    Some(if game.starts_with("Pack/") { (Kind::Pack, false) } else { (Kind::Replaced, false) })
}

fn is_map(game: &str) -> bool {
    game.starts_with("Banc/") && game.ends_with(".bcett.byml")
}

/// The map files the mod holds (RomFS paths without ".zs"): loose, as a source, or in a scene's pack.
fn map_files(paths: &[String]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for path in paths {
        if let Some(source) = path.strip_prefix("source/").filter(|s| is_map(s)) {
            found.insert(source.to_string());
        } else if let Some(game) = path.strip_prefix("romfs/").map(game_path) {
            if is_map(game) {
                found.insert(game.to_string());
            } else if let Some(&Storage::ScenePack(before, after)) = bcett::STORAGE.get() {
                if let Some(scene) = game.strip_prefix(before).and_then(|g| g.strip_suffix(after)) {
                    found.insert(format!("Banc/{scene}.bcett.byml"));
                }
            }
        }
    }
    found
}

/// A map file (RomFS path, without ".zs") as `romfs`'s game ships it, whichever way the game stores it. None: it has none.
pub fn shipped(romfs: &std::path::Path, path: &str) -> Result<Option<Byml>, String> {
    let read = |p: &str| -> Result<Option<Vec<u8>>, String> {
        match std::fs::read(romfs.join(p)) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{p}: {e}")),
        }
    };
    map_from(romfs, path, &|p| read(p))
}

/// A map file out of the files `read` gives (RomFS paths, ".zs"): loose, else in its scene's pack.
fn map_from(romfs: &std::path::Path, path: &str, read: &dyn Fn(&str) -> Result<Option<Vec<u8>>, String>) -> Result<Option<Byml>, String> {
    match bcett::STORAGE.get().unwrap_or(&Storage::Loose) {
        Storage::Loose => {
            let Some(z) = read(&format!("{path}.zs"))? else { return Ok(None) };
            let source = zs_dic::decompress_with_dict(&z, &bcett::dictionary(romfs)?)?;
            byml::parse(&source).map(Some)
        }
        &Storage::ScenePack(before, after) => {
            let scene = bcett::scene_of(path).ok_or_else(|| format!("{path} is no scene's map file"))?;
            let pack = format!("{before}{scene}{after}.zs");
            let Some(z) = read(&pack)? else { return Ok(None) };
            let archive = zstd::stream::decode_all(&z[..]).map_err(|e| format!("{pack}: {e}"))?;
            let (files, _) = archive_writer::read(&archive).map_err(|e| format!("{pack}: {e}"))?;
            files.iter().find(|f| f.name == path).map(|f| byml::parse(&f.data)).transpose()
        }
    }
}

/// The map file as the mod has it: as the editor last made it, else read from the mod's own file (a mod made elsewhere).
fn mine(project: &Project, staged: &ModBuilder, file: &str) -> Result<Option<Byml>, String> {
    if let Some(source) = project.saved_source(staged, file) {
        return byml::parse(&source).map(Some);
    }
    map_from(&project.romfs, file, &|p| Ok(project.mod_file(staged, &format!("romfs/{p}")))).map_err(|e| format!("cannot be compared: {e}"))
}

/// The other file of a map file's area, as in the document.
pub(in crate::profile::engines::modulesystem::editor) fn other_half(file: &str) -> Option<String> {
    if let Some(area) = file.strip_suffix("_Static.bcett.byml") {
        return Some(format!("{area}_Dynamic.bcett.byml"));
    }
    file.strip_suffix("_Dynamic.bcett.byml").map(|area| format!("{area}_Static.bcett.byml"))
}

fn hash_of(b: &Byml) -> Option<u64> {
    b.get("Hash").and_then(Byml::as_u64)
}

pub(in crate::profile::engines::modulesystem::editor) fn actors(doc: &Byml) -> Vec<(u64, &Byml)> {
    doc.get("Actors").and_then(Byml::as_array).unwrap_or_default().iter().filter_map(|a| Some((hash_of(a)?, a))).collect()
}

pub(in crate::profile::engines::modulesystem::editor) fn rails_of(doc: &Byml) -> Vec<(u64, &Byml)> {
    doc.get(rails::FIELD).and_then(Byml::as_array).unwrap_or_default().iter().filter_map(|a| Some((hash_of(a)?, a))).collect()
}

pub(in crate::profile::engines::modulesystem::editor) fn gyaml(b: &Byml) -> String {
    b.get("Gyaml").and_then(Byml::as_str).unwrap_or_default().to_string()
}

/// The hashes the mod removed from a map file and its area's other file: removing an entry takes the references to it out
/// of both.
fn removed_in_area(file: &str, docs: &BTreeMap<String, (Option<Byml>, Byml)>) -> Vec<u64> {
    let mut removed = Vec::new();
    for f in std::iter::once(file.to_string()).chain(other_half(file)) {
        if let Some((Some(shipped), mine)) = docs.get(&f) {
            let kept: BTreeSet<u64> = actors(mine).into_iter().map(|(h, _)| h).collect();
            removed.extend(actors(shipped).into_iter().map(|(h, _)| h).filter(|h| !kept.contains(h)));
        }
    }
    removed
}

/// `doc` with the entries `hashes` removed, and what refers to them.
fn without(doc: &Byml, hashes: &[u64]) -> Byml {
    let mut doc = doc.clone();
    for &h in hashes {
        remove_entry(&mut doc, h);
    }
    doc
}

fn place(entry: &Byml, key: &str) -> Byml {
    entry.get(key).cloned().unwrap_or_else(|| Byml::Array(vec![Byml::F32(if key == "Scale" { 1.0 } else { 0.0 }); 3]))
}

const PLACE: [&str; 3] = ["Translate", "Rotate", "Scale"];

/// The map file `mine` against `shipped` (None: the game has no such file). `removed` are the hashes removed in the file's
/// area: what refers to them is not a change of its own.
fn diff(file: &str, shipped: Option<&Byml>, mine: &Byml, removed: &[u64]) -> Vec<EntryChange> {
    let expected = shipped.map(|s| without(s, removed));
    let change = |hash, label: String, what, before: Option<&Byml>, after: Option<&Byml>| EntryChange {
        file: file.to_string(),
        hash,
        label,
        what,
        before: before.cloned(),
        after: after.cloned(),
    };
    let mut out = Vec::new();
    let was: BTreeMap<u64, &Byml> = shipped.map(actors).unwrap_or_default().into_iter().collect();
    let kept: BTreeMap<u64, &Byml> = expected.as_ref().map(actors).unwrap_or_default().into_iter().collect();
    for (hash, entry) in actors(mine) {
        match (was.get(&hash), kept.get(&hash)) {
            (Some(&before), Some(&target)) => {
                if PLACE.iter().any(|k| place(target, k) != place(entry, k)) {
                    out.push(change(hash, gyaml(entry), What::Moved, Some(before), Some(entry)));
                }
                let names: Vec<&String> = target.as_dict().into_iter().chain(entry.as_dict()).flat_map(|d| d.keys()).collect();
                let names: BTreeSet<&String> = names.into_iter().filter(|k| !NOT_FIELDS.contains(&k.as_str())).collect();
                let names: Vec<String> = names.into_iter().filter(|k| target.get(k) != entry.get(k)).cloned().collect();
                if !names.is_empty() {
                    out.push(change(hash, gyaml(entry), What::Changed(names), Some(before), Some(entry)));
                }
            }
            _ => out.push(change(hash, gyaml(entry), What::Added, None, Some(entry))),
        }
    }
    let now: BTreeSet<u64> = actors(mine).into_iter().map(|(h, _)| h).collect();
    for (hash, entry) in shipped.map(actors).unwrap_or_default() {
        if !now.contains(&hash) {
            out.push(change(hash, gyaml(entry), What::Removed, Some(entry), None));
        }
    }
    // Rails, and the sections that are neither.
    let (target_rails, mine_rails) = (expected.as_ref().map(rails_of).unwrap_or_default(), rails_of(mine));
    let label = |r: &Byml| Some(gyaml(r)).filter(|g| !g.is_empty()).unwrap_or_else(|| "Rail".to_string());
    for &(hash, rail) in &mine_rails {
        match target_rails.iter().find(|(h, _)| *h == hash) {
            None => out.push(change(hash, label(rail), What::Rail(RailChange::Added), None, Some(rail))),
            Some((_, target)) if *target != rail => {
                let before = shipped.map(rails_of).unwrap_or_default().into_iter().find(|(h, _)| *h == hash).map(|(_, r)| r);
                out.push(change(hash, label(rail), What::Rail(RailChange::Changed), before, Some(rail)));
            }
            _ => {}
        }
    }
    for (hash, rail) in shipped.map(rails_of).unwrap_or_default() {
        if !mine_rails.iter().any(|(h, _)| *h == hash) {
            out.push(change(hash, label(rail), What::Rail(RailChange::Removed), Some(rail), None));
        }
    }
    let sections = |d: &Byml| -> BTreeSet<String> {
        d.as_dict().into_iter().flat_map(|m| m.keys()).filter(|k| k.as_str() != "Actors" && k.as_str() != rails::FIELD).cloned().collect()
    };
    let mut names = sections(mine);
    names.extend(expected.as_ref().map(sections).unwrap_or_default());
    for name in names {
        let target = expected.as_ref().and_then(|e| e.get(&name));
        if target != mine.get(&name) {
            let before = shipped.and_then(|s| s.get(&name));
            out.push(change(0, name.clone(), What::Section(name.clone()), before, mine.get(&name)));
        }
    }
    out
}

/// Sets `key` of the dictionary `entry` to `to`, or removes it.
fn set_key(entry: &mut Byml, key: &str, to: Option<&Byml>) {
    if let Byml::Dict(d) = entry {
        match to {
            Some(v) => {
                d.insert(key.to_string(), v.clone());
            }
            None => {
                d.remove(key);
            }
        }
    }
}

fn entry_mut(doc: &mut Byml, hash: u64) -> Option<&mut Byml> {
    let Byml::Dict(root) = doc else { return None };
    let Some(Byml::Array(a)) = root.get_mut("Actors") else { return None };
    a.iter_mut().find(|e| hash_of(e) == Some(hash))
}

/// The document `mine` with the references to the entry `hash` (which `removed` are removed with, in its area) put back where
/// the mod left them as `shipped` has them but for the removal: what the user edited stays.
fn restore_references(mine: &mut Byml, shipped: &Byml, removed: &[u64], hash: u64) {
    let others: Vec<u64> = removed.iter().copied().filter(|h| *h != hash).collect();
    let (expected, target) = (without(shipped, removed), without(shipped, &others));
    let keys: BTreeSet<String> = [mine.as_dict(), expected.as_dict(), target.as_dict()].into_iter().flatten().flat_map(|d| d.keys().cloned()).collect();
    for key in keys.iter().filter(|k| k.as_str() != "Actors") {
        if mine.get(key) == expected.get(key) && target.get(key) != expected.get(key) {
            set_key(mine, key, target.get(key));
        }
    }
    for (h, tar) in actors(&target) {
        let (Some(exp), true) = (actors(&expected).into_iter().find(|(x, _)| *x == h).map(|(_, e)| e), h != hash) else { continue };
        let Some(entry) = entry_mut(mine, h) else { continue };
        let names: BTreeSet<String> = [exp.as_dict(), tar.as_dict()].into_iter().flatten().flat_map(|d| d.keys().cloned()).collect();
        for name in names {
            if entry.get(&name) == exp.get(&name) && tar.get(&name) != exp.get(&name) {
                set_key(entry, &name, tar.get(&name));
            }
        }
    }
}

/// The map file `mine` with `change` reverted, given the file as shipped and the hashes removed in its area.
fn reverted(mine: &Byml, shipped: Option<&Byml>, removed: &[u64], change: &EntryChange) -> Result<Byml, String> {
    let mut doc = mine.clone();
    let target = shipped.map(|s| without(s, removed));
    let from_target = |hash: u64| target.as_ref().and_then(|t| actors(t).into_iter().find(|(h, _)| *h == hash).map(|(_, e)| e.clone()));
    let missing = || format!("{} is not in {}", change.label, change.file);
    match &change.what {
        What::Moved | What::Changed(_) => {
            let keys: Vec<&str> = match &change.what {
                What::Changed(names) => names.iter().map(String::as_str).collect(),
                _ => PLACE.to_vec(),
            };
            let was = from_target(change.hash).ok_or_else(|| format!("{} is not in the game's {}", change.label, change.file))?;
            let entry = entry_mut(&mut doc, change.hash).ok_or_else(missing)?;
            for key in keys {
                set_key(entry, key, was.get(key));
            }
        }
        What::Added => remove_entry(&mut doc, change.hash),
        What::Removed => {
            let (shipped, entry) = (shipped.ok_or_else(missing)?, change.before.clone().ok_or_else(missing)?);
            let at = actors(shipped).iter().position(|(h, _)| *h == change.hash);
            let Byml::Dict(root) = &mut doc else { return Err(format!("{} is not a map file", change.file)) };
            let Byml::Array(list) = root.entry("Actors".to_string()).or_insert_with(|| Byml::Array(Vec::new())) else {
                return Err(format!("{} has no actors", change.file));
            };
            list.insert(at.unwrap_or(list.len()).min(list.len()), entry);
            restore_references(&mut doc, shipped, removed, change.hash);
        }
        What::Rail(kind) => {
            let Byml::Dict(root) = &mut doc else { return Err(format!("{} is not a map file", change.file)) };
            let mut list = match root.remove(rails::FIELD) {
                Some(Byml::Array(a)) => a,
                _ => Vec::new(),
            };
            let at = list.iter().position(|r| hash_of(r) == Some(change.hash));
            match (kind, at, change.before.clone()) {
                (RailChange::Added, Some(i), _) => {
                    list.remove(i);
                }
                (RailChange::Changed, Some(i), Some(before)) => list[i] = before,
                (RailChange::Removed, None, Some(before)) => list.push(before),
                _ => return Err(format!("the rail of {} is not as it was changed", change.file)),
            }
            // A map file with no rails has no Rails section, as the game's files have it.
            if !list.is_empty() {
                root.insert(rails::FIELD.to_string(), Byml::Array(list));
            }
        }
        What::Section(name) => {
            let was = target.as_ref().and_then(|t| t.get(name)).cloned();
            set_key(&mut doc, name, was.as_ref());
        }
    }
    Ok(doc)
}

/// The map files of the change's area as the mod has them with the change reverted (each with its shipped file): the file,
/// and for a removal the area's other file, whose references to the entry come back.
fn reverted_files(
    project: &Project,
    staged: &ModBuilder,
    change: &EntryChange,
    shipped: &dyn Fn(&str) -> Result<Option<Byml>, String>,
) -> Result<Vec<(String, Byml, Option<Byml>)>, String> {
    let mut docs: BTreeMap<String, (Option<Byml>, Byml)> = BTreeMap::new();
    for f in std::iter::once(change.file.clone()).chain(other_half(&change.file)) {
        if let Some(m) = mine(project, staged, &f)? {
            docs.insert(f.clone(), (shipped(&f)?, m));
        }
    }
    let removed = removed_in_area(&change.file, &docs);
    let (was, now) = docs.remove(&change.file).ok_or_else(|| format!("the mod has no {}", change.file))?;
    let mut out = vec![(change.file.clone(), reverted(&now, was.as_ref(), &removed, change)?, was)];
    if change.what == What::Removed {
        for (f, (was, mut now)) in docs {
            if let Some(was) = &was {
                restore_references(&mut now, was, &removed, change.hash);
            }
            out.push((f, now, was));
        }
    }
    Ok(out)
}

/// Reverts one change of an entry: the map file goes into `staged` as the mod has it without the change, with its collision
/// (an entry moved goes back with its collision, an entry added loses it); `placed` is where the file is placed (a 3x4
/// matrix by rows; identity for most). A map file left as shipped leaves the mod. `staged` is left as it was on failure.
/// On the game's main thread.
pub fn revert_entry(project: &Project, staged: &mut ModBuilder, change: &EntryChange, placed: &[f32; 12]) -> Result<(), String> {
    let mut work = staged.clone();
    let shipped_of = |f: &str| shipped(&project.romfs, f);
    let files = reverted_files(project, &work, change, &shipped_of)?;
    for (file, doc, was) in files {
        stage_map(project, &mut work, &file, &doc, was.as_ref())?;
    }
    let entry = MapEntry { file: change.file.clone(), placed: *placed };
    match (&change.what, &change.before, &change.after) {
        (What::Moved, Some(before), Some(after)) => {
            let world = |e: &Byml| transform_of(e).in_world(placed);
            let moved = [crate::profile::engines::modulesystem::engine::physics::bphsc::Moved { hash: change.hash, entry: &entry, from: world(after), to: world(before) }];
            crate::profile::engines::modulesystem::engine::physics::bphsc::stage(&mut work, project, &moved)?;
        }
        (What::Added, ..) => {
            crate::profile::engines::modulesystem::engine::physics::bphsc::stage_changes(&mut work, project, &[crate::profile::engines::modulesystem::engine::physics::bphsc::Removed { hash: change.hash, entry: &entry }], &[])?;
        }
        _ => {}
    }
    drop_consequences(project, &mut work);
    *staged = work;
    Ok(())
}

/// The place an entry has in its file.
pub(in crate::profile::engines::modulesystem::editor) fn transform_of(entry: &Byml) -> Transform {
    let get = |key: &str| {
        let list = place(entry, key);
        let v = list.as_array().unwrap_or_default();
        [0, 1, 2].map(|i| v.get(i).and_then(Byml::as_f32).unwrap_or(0.0))
    };
    Transform { position: get("Translate"), rotation: get("Rotate"), scale: get("Scale") }
}

/// The map file `file` as `doc` in `staged`: as a file of the mod, or, where it is as shipped and the game keeps it loose,
/// not in the mod at all.
fn stage_map(project: &Project, staged: &mut ModBuilder, file: &str, doc: &Byml, shipped: Option<&Byml>) -> Result<(), String> {
    if shipped == Some(doc) && !matches!(bcett::STORAGE.get(), Some(Storage::ScenePack(..))) {
        remove_file(staged, &format!("romfs/{file}.zs"));
        return Ok(());
    }
    bcett::stage(staged, project, &format!("{file}.zs"), doc)
}

/// Takes `path` (relative to the mod's folder) and its source out of `staged`.
fn remove_file(staged: &mut ModBuilder, path: &str) {
    staged.remove(path);
    if let Some(rest) = path.strip_prefix("romfs/") {
        staged.remove_source(rest);
    }
}

/// Takes out of the mod the files that are only consequences, once nothing else is left of what they came from.
fn drop_consequences(project: &Project, staged: &mut ModBuilder) {
    let paths = project.mod_paths(staged);
    let maps = map_files(&paths);
    let table = resource_size_table::path(&project.romfs);
    let listed: Vec<(&String, bool)> =
        paths.iter().filter_map(|p| classify(p, table.as_deref(), &maps).map(|(_, consequence)| (p, consequence))).collect();
    if maps.is_empty() && listed.iter().all(|(_, consequence)| *consequence) {
        for (path, _) in listed {
            remove_file(staged, path);
        }
    }
}

/// Reverts one file of the mod to the game's: it leaves the mod, with its source and, if nothing but consequences of changes
/// is left, the files that were only consequences. A map file that stays in the game's scene pack is written as shipped. Revert
/// a consequence through its cause. `staged` is left as it was on failure. On the game's main thread for a map file kept in
/// a pack, any thread else.
pub fn revert_file(project: &Project, staged: &mut ModBuilder, file: &FileChange) -> Result<(), String> {
    let mut work = staged.clone();
    let path = &file.path;
    if file.kind == Kind::Map {
        let game = game_path(path.strip_prefix("romfs/").unwrap_or(path)).to_string();
        match bcett::STORAGE.get() {
            Some(Storage::ScenePack(..)) => {
                let doc = shipped(&project.romfs, &game)?.ok_or_else(|| format!("the game has no {game}"))?;
                bcett::stage(&mut work, project, &format!("{game}.zs"), &doc)?;
            }
            _ => remove_file(&mut work, &format!("romfs/{game}.zs")),
        }
    } else {
        remove_file(&mut work, path);
    }
    drop_consequences(project, &mut work);
    *staged = work;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arr(v: [f32; 3]) -> Byml {
        Byml::Array(v.map(Byml::F32).to_vec())
    }

    fn actor(hash: u64, gyaml: &str, at: [f32; 3]) -> Byml {
        Byml::Dict(BTreeMap::from([
            ("Gyaml".to_string(), Byml::String(gyaml.to_string())),
            ("Hash".to_string(), Byml::U64(hash)),
            ("Translate".to_string(), arr(at)),
        ]))
    }

    fn map(actors: Vec<Byml>, rails: Vec<Byml>) -> Byml {
        let mut root = BTreeMap::from([("Actors".to_string(), Byml::Array(actors))]);
        if !rails.is_empty() {
            root.insert("Rails".to_string(), Byml::Array(rails));
        }
        Byml::Dict(root)
    }

    fn rail(hash: u64, x: f32) -> Byml {
        Byml::Dict(BTreeMap::from([("Hash".to_string(), Byml::U64(hash)), ("Gyaml".to_string(), Byml::String("Rail".into())), ("X".to_string(), Byml::F32(x))]))
    }

    fn with_field(mut a: Byml, name: &str, v: Byml) -> Byml {
        set_key(&mut a, name, Some(&v));
        a
    }

    const FILE: &str = "Banc/A_Static.bcett.byml";

    fn shipped_map() -> Byml {
        map(vec![actor(1, "Tree", [0.0; 3]), actor(2, "Rock", [1.0, 0.0, 0.0]), actor(3, "Bush", [2.0, 0.0, 0.0])], vec![rail(9, 0.0)])
    }

    /// A mod folder holding `mine` as the editor saves a map file's source, and what a read of it finds against the shipped map.
    fn read_of(mine: Option<&Byml>, name: &str) -> Changes {
        let root = std::env::temp_dir().join(format!("nxport-changes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = Project { romfs: root.join("game"), dir: Some(root.join("edits")) };
        let mut b = ModBuilder::default();
        if let Some(m) = mine {
            b.set(format!("romfs/{FILE}.zs"), vec![0]);
            b.set_source(FILE, byml::write(m));
        }
        b.set("romfs/Phive/x.Nin_NX_NVN.bphsc.zs", vec![1]);
        b.set("exefs/main.pchtxt", vec![2]);
        project.save(&b).unwrap();
        let shipped = shipped_map();
        let changes = read_with(&project, &ModBuilder::default(), &|_| Ok(Some(shipped.clone()))).unwrap();
        std::fs::remove_dir_all(&root).ok();
        changes
    }

    #[test]
    fn an_unchanged_map_file_has_no_changes() {
        let changes = read_of(Some(&shipped_map()), "same");
        assert!(changes.entries.is_empty());
        // The files that are not map files are listed, collision as a consequence.
        let kinds: Vec<_> = changes.files.iter().map(|f| (f.kind, f.consequence)).collect();
        assert_eq!(kinds, vec![(Kind::Exefs, false), (Kind::Collision, true)]);
    }

    #[test]
    fn moved_changed_added_removed_and_rails() {
        let mut mine = shipped_map();
        let Byml::Dict(root) = &mut mine else { unreachable!() };
        let Some(Byml::Array(list)) = root.get_mut("Actors") else { unreachable!() };
        list[0] = actor(1, "Tree", [5.0, 0.0, 0.0]);
        list[1] = with_field(actor(2, "Rock", [1.0, 0.0, 0.0]), "Size", Byml::F32(2.0));
        list.remove(2);
        list.push(actor(4, "Sign", [9.0, 0.0, 0.0]));
        root.insert("Rails".to_string(), Byml::Array(vec![rail(9, 1.0), rail(10, 0.0)]));

        let changes = read_of(Some(&mine), "diff");
        let got: Vec<(u64, What)> = changes.entries.iter().map(|c| (c.hash, c.what.clone())).collect();
        assert_eq!(
            got,
            vec![
                (1, What::Moved),
                (2, What::Changed(vec!["Size".to_string()])),
                (4, What::Added),
                (3, What::Removed),
                (9, What::Rail(RailChange::Changed)),
                (10, What::Rail(RailChange::Added)),
            ]
        );
        assert_eq!(changes.entries[3].label, "Bush");
        assert!(changes.entries[2].before.is_none() && changes.entries[3].after.is_none());
    }

    #[test]
    fn what_refers_to_a_removed_entry_is_no_change_of_its_own() {
        let linked = |h, to: Option<u64>| {
            let a = actor(h, "Tree", [0.0; 3]);
            match to {
                Some(t) => with_field(a, "Links", Byml::Array(vec![Byml::U64(t)])),
                None => a,
            }
        };
        let shipped = map(vec![linked(1, Some(2)), linked(2, None)], vec![]);
        let mine = map(vec![linked(1, None)], vec![]);
        let got = diff(FILE, Some(&shipped), &mine, &[2]);
        assert_eq!(got.iter().map(|c| (c.hash, c.what.clone())).collect::<Vec<_>>(), vec![(2, What::Removed)]);
        // Reverting the removal brings the reference back.
        let back = reverted(&mine, Some(&shipped), &[2], &got[0]).unwrap();
        assert_eq!(back, map(vec![linked(1, Some(2)), linked(2, None)], vec![]));
    }

    #[test]
    fn a_new_map_file_is_all_added() {
        let got = diff(FILE, None, &shipped_map(), &[]);
        assert_eq!(got.iter().filter(|c| c.what == What::Added).count(), 3);
        assert!(got.iter().any(|c| c.what == What::Rail(RailChange::Added)));
    }

    #[test]
    fn each_change_is_reverted_alone() {
        let shipped = shipped_map();
        let mut mine = shipped.clone();
        let Byml::Dict(root) = &mut mine else { unreachable!() };
        let Some(Byml::Array(list)) = root.get_mut("Actors") else { unreachable!() };
        list[0] = actor(1, "Tree", [5.0, 0.0, 0.0]);
        list[1] = with_field(actor(2, "Rock", [1.0, 0.0, 0.0]), "Size", Byml::F32(2.0));
        list.remove(2);
        list.push(actor(4, "Sign", [9.0, 0.0, 0.0]));
        root.insert("Rails".to_string(), Byml::Array(vec![rail(9, 1.0), rail(10, 0.0)]));

        let mut doc = mine.clone();
        let mut left = 6;
        for _ in 0..6 {
            let kept: Vec<u64> = actors(&doc).into_iter().map(|(h, _)| h).collect();
            let removed: Vec<u64> = actors(&shipped).into_iter().map(|(h, _)| h).filter(|h| !kept.contains(h)).collect();
            let changes = diff(FILE, Some(&shipped), &doc, &removed);
            assert_eq!(changes.len(), left, "{changes:?}");
            doc = reverted(&doc, Some(&shipped), &removed, &changes[0]).unwrap();
            left -= 1;
        }
        // Back to the shipped file, the removed entry in its place.
        assert_eq!(doc, shipped);
    }

    #[test]
    fn a_map_file_left_as_shipped_leaves_the_mod_with_what_only_it_needed() {
        let root = std::env::temp_dir().join(format!("nxport-changes-revert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("game/System/Resource")).unwrap();
        std::fs::write(root.join("game/System/Resource/ResourceSizeTable.Product.100.rsizetable.zs"), [0]).unwrap();
        let project = Project { romfs: root.join("game"), dir: Some(root.join("edits")) };
        let mut b = ModBuilder::default();
        b.set(format!("romfs/{FILE}.zs"), vec![0]);
        b.set_source(FILE, byml::write(&shipped_map()));
        b.set("romfs/System/Resource/ResourceSizeTable.Product.100.rsizetable.zs", vec![1]);
        b.set_source("System/Resource/ResourceSizeTable.Product.100.rsizetable.zs", vec![1]);
        b.set("romfs/Phive/x.Nin_NX_NVN.bphsc.zs", vec![1]);
        project.save(&b).unwrap();

        let mut staged = ModBuilder::default();
        let own = FileChange { path: format!("romfs/{FILE}.zs"), kind: Kind::Map, consequence: false, note: None };
        revert_file(&project, &mut staged, &own).unwrap();
        project.save(&staged).unwrap();
        assert!(project.mod_paths(&ModBuilder::default()).is_empty(), "{:?}", project.mod_paths(&ModBuilder::default()));

        // With another file of the mod's own left, the consequences stay.
        let mut b = ModBuilder::default();
        b.set("romfs/TerrainArc/x.hght.ta.zs", vec![1]);
        b.set("romfs/Phive/x.Nin_NX_NVN.bphsc.zs", vec![1]);
        project.save(&b).unwrap();
        let mut staged = ModBuilder::default();
        let collision = FileChange { path: "romfs/Phive/x.Nin_NX_NVN.bphsc.zs".into(), kind: Kind::Collision, consequence: true, note: None };
        revert_file(&project, &mut staged, &collision).unwrap();
        assert_eq!(project.mod_paths(&staged), vec!["romfs/TerrainArc/x.hght.ta.zs".to_string()]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn reverting_through_the_files_gives_the_shipped_file() {
        let shipped = shipped_map();
        let mut mine = shipped.clone();
        let Byml::Dict(root) = &mut mine else { unreachable!() };
        let Some(Byml::Array(list)) = root.get_mut("Actors") else { unreachable!() };
        list[0] = actor(1, "Tree", [5.0, 0.0, 0.0]);

        let root = std::env::temp_dir().join(format!("nxport-changes-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = Project { romfs: root.join("game"), dir: Some(root.join("edits")) };
        let mut b = ModBuilder::default();
        b.set_source(FILE, byml::write(&mine));
        project.save(&b).unwrap();
        let provide = |_: &str| Ok(Some(shipped.clone()));
        let changes = read_with(&project, &ModBuilder::default(), &provide).unwrap();
        assert_eq!(changes.entries.len(), 1);
        let docs = reverted_files(&project, &ModBuilder::default(), &changes.entries[0], &provide).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].1, shipped);
        std::fs::remove_dir_all(&root).ok();
    }
}
