// The changes written into the mod's copies of the map files.

use super::*;

impl Document {
    /// Adds what changed since the last save to `staged`, in its copies of the map files: placements and parameters,
    /// entries added, and entries removed with everything that refers to them in both files of their area.
    pub fn stage(&self, staged: &mut ModBuilder, project: &Project) -> Result<(), String> {
        let mut files: BTreeMap<String, Vec<(u64, &Item)>> = BTreeMap::new();
        for (&hash, item) in self.items.iter().filter(|(_, i)| i.changed()) {
            let entry = item.entry.as_ref().ok_or_else(|| format!("the map file of {} was not found", item.label))?;
            files.entry(entry.file.clone()).or_default().push((hash, item));
            if item.exists_saved && !item.exists_now {
                if let Some(other) = other_half(&entry.file) {
                    files.entry(other).or_default();
                }
            }
        }
        for (file, _) in self.rails.iter().filter(|(_, r)| r.saved != r.now) {
            files.entry(file.clone()).or_default();
        }
        let removed: Vec<u64> =
            self.items.iter().filter(|(_, i)| i.exists_saved && !i.exists_now).map(|(&h, _)| h).collect();
        for (file, items) in files {
            let path = format!("{file}.zs");
            let mut doc = bcett::open(staged, project, &path)?;
            for &(hash, item) in &items {
                if item.exists_saved && item.exists_now {
                    apply(&mut doc, hash, item).map_err(|e| format!("{} {e} {path}", item.label))?;
                }
            }
            // Copies before removals: an entry copied and then removed is copied as it was.
            for &(hash, item) in items.iter().filter(|(_, i)| !i.exists_saved && i.exists_now) {
                let added = match &item.new_type {
                    Some(name) => add_new(&mut doc, hash, name, item),
                    None => add_copy(&mut doc, hash, item),
                };
                added.map_err(|e| format!("{} {e} {path}", item.label))?;
            }
            for &hash in &removed {
                remove_entry(&mut doc, hash);
            }
            if let Some(r) = self.rails.get(&file).filter(|r| r.saved != r.now) {
                set_rails_section(&mut doc, &r.now);
            }
            bcett::stage(staged, project, &path, &doc)?;
        }
        // Their collision where it is now, in their sections' static compound files.
        let moved: Vec<crate::profile::engines::modulesystem::engine::physics::bphsc::Moved> = self
            .items
            .iter()
            .filter(|(_, i)| i.changed() && i.exists_saved && i.exists_now && i.now != i.saved)
            .filter_map(|(&hash, i)| Some(crate::profile::engines::modulesystem::engine::physics::bphsc::Moved { hash, entry: i.entry.as_ref()?, from: i.saved, to: i.now }))
            .collect();
        crate::profile::engines::modulesystem::engine::physics::bphsc::stage(staged, project, &moved)?;
        self.stage_baked(staged, project)?;
        crate::profile::engines::modulesystem::terrain::sculpt::stage(staged, project)?;
        Ok(())
    }

    /// The entries of map files moved since the last save, and where they are.
    pub fn moved(&self) -> impl Iterator<Item = (u64, Transform)> + '_ {
        self.items.iter().filter(|(_, i)| i.changed() && i.exists_saved && i.exists_now && i.now != i.saved).map(|(&hash, i)| (hash, i.now))
    }

    /// Entries removed or added since the last save, in the section collision files that bake the objects of the types the game
    /// draws only: removed ones lose their collision, added ones (copies of an entry with it, or of the same actor type) get it.
    pub(super) fn stage_baked(&self, staged: &mut ModBuilder, project: &Project) -> Result<(), String> {
        let removed: Vec<crate::profile::engines::modulesystem::engine::physics::bphsc::Removed> = self
            .items
            .iter()
            .filter(|(_, i)| i.exists_saved && !i.exists_now)
            .filter_map(|(&hash, i)| Some(crate::profile::engines::modulesystem::engine::physics::bphsc::Removed { hash, entry: i.entry.as_ref()? }))
            .collect();
        let mut added = Vec::new();
        for (&hash, i) in self.items.iter().filter(|(_, i)| !i.exists_saved && i.exists_now) {
            let Some(entry) = i.entry.as_ref() else { continue };
            // Entries of the same actor type in the map file, the original of a copy first.
            let mut templates: Vec<(u64, Transform)> = Vec::new();
            if let Some(from) = i.copy_of.and_then(|h| self.items.get(&h).map(|t| (h, t))) {
                templates.push((from.0, from.1.saved));
            }
            let gyaml = i.new_type.clone().or_else(|| i.copy_of.and_then(|h| self.area(&entry.file).ok().and_then(|a| a.entries.get(&h)).map(|e| e.gyaml.clone())));
            if let Some(gyaml) = gyaml {
                for (&h, t) in self.items.iter().filter(|(&h, t)| h != hash && t.exists_saved && t.entry.as_ref().is_some_and(|e| e.file == entry.file)) {
                    if self.area(&entry.file).ok().and_then(|a| a.entries.get(&h)).is_some_and(|e| e.gyaml == gyaml) && !templates.iter().any(|x| x.0 == h) {
                        templates.push((h, t.saved));
                    }
                }
            }
            if !templates.is_empty() {
                added.push(crate::profile::engines::modulesystem::engine::physics::bphsc::Added { hash, entry, templates, to: i.now, second_hash: i.new_type.as_ref().map(|_| 0) });
            }
        }
        // Those without collision made keep the bodies made for them at load.
        crate::profile::engines::modulesystem::engine::physics::bphsc::stage_changes(staged, project, &removed, &added).map(drop)
    }
}

/// Reads the fields of the entry `hash` from its map file: the game does, with its tools.
pub(super) fn read_parameters(project: Project, file: String, hash: u64) -> Parameters {
    let (done, result) = channel();
    crate::profile::game_thread::post(move || {
        let read = || {
            let mut doc = bcett::open(&ModBuilder::default(), &project, &file)?;
            let entry = find(&mut doc, hash).ok_or_else(|| format!("it is not in {file}"))?;
            Ok(entry.iter().filter(|(k, _)| !NOT_FIELDS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect())
        };
        let _ = done.send(read());
    });
    Parameters::Reading(result)
}

/// Reads the entries of a map file, for its links: the game does, with its tools.
pub(super) fn read_area(project: Project, file: String) -> AreaRead {
    let (done, result) = channel();
    crate::profile::game_thread::post(move || {
        let _ = done.send(bcett::open(&ModBuilder::default(), &project, &file).map(|doc| Area::of(&doc)));
    });
    AreaRead::Reading(result)
}

/// The entry `hash` of a map file.
pub(super) fn find(doc: &mut Byml, hash: u64) -> Option<&mut BTreeMap<String, Byml>> {
    let Byml::Dict(root) = doc else { return None };
    let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return None };
    actors.iter_mut().find_map(|a| match a {
        Byml::Dict(d) if d.get("Hash").and_then(Byml::as_u64) == Some(hash) => Some(d),
        _ => None,
    })
}

/// Sets what `edit` changed in the map file's entry `hash`.
pub(super) fn apply(doc: &mut Byml, hash: u64, edit: &Item) -> Result<(), &'static str> {
    let entry = find(doc, hash).ok_or("is not in")?;
    let placed = edit.entry.as_ref().map_or(transform::IDENTITY, |e| e.placed);
    // The file's places are relative to where it is placed itself.
    let (Some(old), Some(new)) = (edit.saved.relative_to(&placed), edit.now.relative_to(&placed)) else {
        return Err("is in a map file placed with a scale:");
    };
    for (key, old, new) in [
        ("Translate", old.position, new.position),
        ("Rotate", old.rotation, new.rotation),
        ("Scale", old.scale, new.scale),
    ] {
        if old != new {
            entry.insert(key.to_string(), Byml::Array(new.map(Byml::F32).to_vec()));
        }
    }
    if let Parameters::Read { saved, now } = &edit.parameters {
        for name in saved.keys().chain(now.keys()) {
            match (saved.get(name), now.get(name)) {
                (was, Some(value)) if was != Some(value) => {
                    entry.insert(name.clone(), value.clone());
                }
                (Some(_), None) => {
                    entry.remove(name);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// The records of an entry of a map file as read: its links, or its rails.
pub(super) fn records_of<'a>(e: &'a links::Entry, field: &str) -> &'a [Byml] {
    if field == rails::FIELD { &e.rails } else { &e.links }
}

/// Gives a map file these rails; with none, it has no Rails section, as the game's files have it.
pub(super) fn set_rails_section(doc: &mut Byml, to: &[Byml]) {
    let Byml::Dict(root) = doc else { return };
    if to.is_empty() {
        root.remove(rails::FIELD);
    } else {
        root.insert(rails::FIELD.to_string(), Byml::Array(to.to_vec()));
    }
}

/// The other file of a map file's area: an area's entries are split into a _Static and a _Dynamic file.
pub(super) fn other_half(file: &str) -> Option<String> {
    if let Some(area) = file.strip_suffix("_Static.bcett.byml") {
        return Some(format!("{area}_Dynamic.bcett.byml"));
    }
    file.strip_suffix("_Dynamic.bcett.byml").map(|area| format!("{area}_Static.bcett.byml"))
}

/// A hash for a copy of the entry `from`: entry hashes are 64 random bits.
pub(super) fn new_hash(from: u64, n: u64) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(from);
    h.write_u64(n);
    h.finish()
}

/// Adds the new entry `hash` to a map file: a copy of the entry it was copied from, under its own hash, where it is placed.
pub(super) fn add_copy(doc: &mut Byml, hash: u64, item: &Item) -> Result<(), &'static str> {
    let from = item.copy_of.ok_or("has no original")?;
    if find(doc, hash).is_some() {
        return Err("has a hash already in");
    }
    let mut entry = find(doc, from).ok_or("has no original in")?.clone();
    // Within its own entry the original's hash only names the entry itself (Hash, its physics IDs, its links' Src).
    entry.values_mut().for_each(|v| rename(v, from, hash));
    // A name is how events find one particular entry: a copy is not that entry.
    entry.remove("Name");
    set_place(&mut entry, item)?;
    // Its fields as edited, with the original's hash named as its own (the name stays the original's).
    if let Parameters::Read { now, .. } = &item.parameters {
        entry.retain(|k, _| NOT_FIELDS.contains(&k.as_str()) || now.contains_key(k));
        for (name, value) in now.iter().filter(|(n, _)| n.as_str() != "Name") {
            let mut value = value.clone();
            rename(&mut value, from, hash);
            entry.insert(name.clone(), value);
        }
    }
    let Byml::Dict(root) = doc else { return Err("is not a map file:") };
    let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return Err("has no actors in") };
    actors.push(Byml::Dict(entry));
    Ok(())
}

/// Gives a map file's entry the place `item` has now, relative to where the map file is placed. The game's files leave out
/// a rotation of zero and a scale of one.
pub(super) fn set_place(entry: &mut BTreeMap<String, Byml>, item: &Item) -> Result<(), &'static str> {
    let placed = item.entry.as_ref().map_or(transform::IDENTITY, |e| e.placed);
    let t = item.now.relative_to(&placed).ok_or("is in a map file placed with a scale:")?;
    entry.insert("Translate".to_string(), Byml::Array(t.position.map(Byml::F32).to_vec()));
    for (key, value, default) in [("Rotate", t.rotation, 0.0), ("Scale", t.scale, 1.0)] {
        if value == [default; 3] {
            entry.remove(key);
        } else {
            entry.insert(key.to_string(), Byml::Array(value.map(Byml::F32).to_vec()));
        }
    }
    Ok(())
}

/// Adds the new entry `hash`, of the actor type `type_name`, to a map file: its name, hash and place, and its fields as edited.
/// Its SRTHash is 0: nothing here makes the game's (not found in the game's code), and copies keep the original's whatever
/// their place.
pub(super) fn add_new(doc: &mut Byml, hash: u64, type_name: &str, item: &Item) -> Result<(), &'static str> {
    if find(doc, hash).is_some() {
        return Err("has a hash already in");
    }
    let mut entry = BTreeMap::from([
        ("Gyaml".to_string(), Byml::String(type_name.to_string())),
        ("Hash".to_string(), Byml::U64(hash)),
        ("SRTHash".to_string(), Byml::U32(0)),
    ]);
    set_place(&mut entry, item)?;
    if let Parameters::Read { now, .. } = &item.parameters {
        entry.extend(now.iter().filter(|(n, _)| !NOT_FIELDS.contains(&n.as_str())).map(|(n, v)| (n.clone(), v.clone())));
    }
    let Byml::Dict(root) = doc else { return Err("is not a map file:") };
    let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return Err("has no actors in") };
    actors.push(Byml::Dict(entry));
    Ok(())
}

pub(super) fn rename(b: &mut Byml, from: u64, to: u64) {
    match b {
        Byml::U64(h) if *h == from => *h = to,
        Byml::Array(a) => a.iter_mut().for_each(|v| rename(v, from, to)),
        Byml::Dict(d) => d.values_mut().for_each(|v| rename(v, from, to)),
        _ => {}
    }
}

/// Takes the entry `hash` out of a map file, with what refers to it: links to and from it, references to it in AI groups,
/// and its place in groups of entries.
pub(in crate::profile::engines::modulesystem::editor) fn remove_entry(doc: &mut Byml, hash: u64) {
    let Byml::Dict(root) = doc else { return };
    for (key, value) in root.iter_mut() {
        match value {
            // Entries refer to it from inside (their links); only its own entry goes.
            Byml::Array(actors) if key == "Actors" => {
                actors.retain(|a| a.get("Hash").and_then(Byml::as_u64) != Some(hash));
                for actor in actors {
                    drop_references(actor, hash);
                }
            }
            _ => {
                drop_references(value, hash);
            }
        }
    }
}

/// Removes from every list in `b` what refers to `hash`: the hash itself, or a record naming it directly. A list this leaves
/// empty is removed with it. Returns whether anything in `b` was removed.
pub(super) fn drop_references(b: &mut Byml, hash: u64) -> bool {
    let names = |v: &Byml| match v {
        Byml::U64(h) => *h == hash,
        Byml::Dict(d) => d.values().any(|v| matches!(v, Byml::U64(h) if *h == hash)),
        _ => false,
    };
    let mut lost = false;
    // Whether `v` lost something and is now an empty list.
    let mut emptied = |v: &mut Byml| {
        let changed = drop_references(v, hash);
        lost |= changed;
        changed && matches!(v, Byml::Array(inner) if inner.is_empty())
    };
    match b {
        Byml::Array(a) => {
            let count = a.len();
            a.retain(|v| !names(v));
            let named = a.len() != count;
            a.retain_mut(|v| !emptied(v));
            lost || named
        }
        Byml::Dict(d) => {
            d.retain(|_, v| !emptied(v));
            lost
        }
        _ => false,
    }
}
