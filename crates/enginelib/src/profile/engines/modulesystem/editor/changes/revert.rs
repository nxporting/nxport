// Taking one change out of the mod again: staged and saved like any other edit.

use super::mod_changes::*;
use std::collections::{BTreeMap, BTreeSet};
use crate::profile::engines::modulesystem::engine::banc::bcett::{self, Storage};
use crate::profile::libs::byaml::byml::Byml;
use crate::profile::engines::modulesystem::editor::document::remove_entry;
use crate::profile::engines::modulesystem::engine::banc::banc_module::PlacedFile;
use crate::profile::engines::modulesystem::engine::banc::rails;
use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::resource_size_table;

/// Reverts one change of an entry: the map file goes into `staged` as the mod has it without the change, with its collision
/// (an entry moved goes back with its collision, an entry added loses it); `placed` is where the file is placed (a 3x4
/// matrix by rows; identity for most). A map file left as shipped leaves the mod. `staged` is left as it was on failure.
/// On the game's main thread.
pub fn revert_entry(project: &Project, staged: &mut ModBuilder, change: &EntryChange, placed: &[f32; 12]) -> Result<(), String> {
    let mut work = staged.clone();
    let shipped_of = |f: &str| bcett::shipped(&project.romfs, f);
    let files = reverted_files(project, &work, change, &shipped_of)?;
    for (file, doc, was) in files {
        stage_map(project, &mut work, &file, &doc, was.as_ref())?;
    }
    let entry = PlacedFile { file: change.file.clone(), placed: *placed };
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
                let doc = bcett::shipped(&project.romfs, &game)?.ok_or_else(|| format!("the game has no {game}"))?;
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

/// The map file `mine` with `change` reverted, given the file as shipped and the hashes removed in its area.
pub(super) fn reverted(mine: &Byml, shipped: Option<&Byml>, removed: &[u64], change: &EntryChange) -> Result<Byml, String> {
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
pub(super) fn reverted_files(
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

/// Sets `key` of the dictionary `entry` to `to`, or removes it.
pub(super) fn set_key(entry: &mut Byml, key: &str, to: Option<&Byml>) {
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

pub(super) fn entry_mut(doc: &mut Byml, hash: u64) -> Option<&mut Byml> {
    let Byml::Dict(root) = doc else { return None };
    let Some(Byml::Array(a)) = root.get_mut("Actors") else { return None };
    a.iter_mut().find(|e| hash_of(e) == Some(hash))
}

/// The document `mine` with the references to the entry `hash` (which `removed` are removed with, in its area) put back where
/// the mod left them as `shipped` has them but for the removal: what the user edited stays.
pub(super) fn restore_references(mine: &mut Byml, shipped: &Byml, removed: &[u64], hash: u64) {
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

/// The map file `file` as `doc` in `staged`: as a file of the mod, or, where it is as shipped and the game keeps it loose,
/// not in the mod at all.
pub(super) fn stage_map(project: &Project, staged: &mut ModBuilder, file: &str, doc: &Byml, shipped: Option<&Byml>) -> Result<(), String> {
    if shipped == Some(doc) && !matches!(bcett::STORAGE.get(), Some(Storage::ScenePack(..))) {
        remove_file(staged, &format!("romfs/{file}.zs"));
        return Ok(());
    }
    bcett::stage(staged, project, &format!("{file}.zs"), doc)
}

/// Takes `path` (relative to the mod's folder) and its source out of `staged`.
pub(super) fn remove_file(staged: &mut ModBuilder, path: &str) {
    staged.remove(path);
    if let Some(rest) = path.strip_prefix("romfs/") {
        staged.remove_source(rest);
    }
}

/// Takes out of the mod the files that are only consequences, once nothing else is left of what they came from.
pub(super) fn drop_consequences(project: &Project, staged: &mut ModBuilder) {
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
