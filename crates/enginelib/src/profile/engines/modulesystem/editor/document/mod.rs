// What the editor has changed: every map entry it has touched, added or removed, the selected one, and the changes in order,
// for undo and redo. The windows show it and change entries through it; it has the game apply each change and stages them
// for a mod's copies of the map files.

use crate::profile::libs::sead::math::transform;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::profile::engines::modulesystem::engine::banc::banc_module::{self, PlacedFile};
use crate::profile::libs::sead::math::transform::Transform;
use crate::profile::engines::modulesystem::engine::banc::bcett;
use crate::profile::libs::byaml::byml::Byml;
use crate::profile::engines::modulesystem::engine::banc::links::{self, Kind};
use crate::profile::engines::modulesystem::engine::banc::live_edits::{self, Made, Place, Shown};
pub use crate::profile::engines::modulesystem::engine::banc::map_file::Fields;
use crate::profile::engines::modulesystem::engine::banc::map_file::MapFile;
use crate::profile::engines::modulesystem::engine::banc::rails;
use crate::horizon::fs::mod_writer::{ModBuilder, Project};

mod entries;
mod kept;
mod map_file;
mod rail_edit;

pub use rail_edit::{HandleEnd, RailSelection};
pub(super) use map_file::remove_entry;
use entries::FileRead;
use map_file::new_hash;
use rail_edit::RailsItem;

/// A map entry the editor has shown: where it was then, where the mod has it, and where it is now.
#[derive(Clone)]
pub struct Item {
    /// The object the editor knows it by (objects::EditorObject::id).
    pub id: u64,
    pub label: String,
    pub entry: Option<PlacedFile>,
    pub original: Transform,
    pub saved: Transform,
    pub now: Transform,
    pub parameters: Parameters,
    /// Whether the entry is in the mod's map file, and whether it is in the document now.
    pub exists_saved: bool,
    pub exists_now: bool,
    /// What an entry added here was made from: an entry of the same map file, or a type.
    pub made: Option<Made>,
    /// Its places are in its map file, not in the world: the file was not loaded yet, and where it is placed is not known.
    pub in_file: bool,
}

/// The fields that name an entry or place it, which the document keeps apart from its others.
pub(super) const NOT_FIELDS: [&str; 6] = ["Hash", "SRTHash", "Gyaml", "Translate", "Rotate", "Scale"];

/// What is known of a map entry's fields but NOT_FIELDS: its map file is read first.
#[derive(Clone)]
pub enum Parameters {
    Reading,
    Read { saved: Fields, now: Fields },
    Unknown(String),
}

/// One change of an entry (by hash).
#[derive(Clone)]
struct Change {
    hash: u64,
    what: What,
}

#[derive(Clone)]
enum What {
    Placement { before: Transform, after: Transform },
    /// A field set, added (`before` None) or taken out (`after` None).
    Parameter { name: String, before: Option<Byml>, after: Option<Byml> },
    Existence { after: bool },
    /// The Rails section of a map file, changed as a change of one of its rails (the change's hash).
    Rails { file: String, before: Vec<Byml>, after: Vec<Byml> },
}

#[derive(Clone, Default)]
pub struct Document {
    /// By entry hash.
    items: BTreeMap<u64, Item>,
    selected: Option<u64>,
    /// An actor the game spawned at run time, selected to be looked at (it has no map entry to edit).
    runtime: Option<u64>,
    /// The changes made, oldest first; those from `done` on are undone.
    changes: Vec<Change>,
    done: usize,
    /// How many of them `take_made` has told of.
    told: usize,
    /// The last change is over: more of the same is a change of its own.
    closed: bool,
    /// The last change is a drag that goes on: more of it extends that change.
    dragging: bool,
    /// Something changed since `take_touched`.
    touched: bool,
    /// Counts the changes, and the map files read.
    version: u64,
    /// The loads of map files as of the last look for the entries whose places are in their files.
    loads: Option<u64>,
    /// The map files read: those of the entries selected, and those opened.
    files: BTreeMap<String, FileRead>,
    /// Where those map files are placed, by map file.
    placements: BTreeMap<String, [f32; 12]>,
    /// The Rails sections of the map files the editor changed, by map file.
    rails: BTreeMap<String, RailsItem>,
    /// The selected rail.
    rail: Option<RailSelection>,
    /// The end of the selected point's handle that is moved instead of the point.
    rail_handle: Option<HandleEnd>,
}

impl Document {
    /// Selects the placed actor `id`; nothing if it is something else.
    pub fn select(&mut self, id: u64, label: &str, project: &Project) {
        let Some(actor) = super::objects::placed_actor(id) else {
            return;
        };
        self.finish_drag();
        let t = actor.transform;
        let item = self.items.entry(actor.hash).or_insert_with(|| {
            let entry = banc_module::map_entry(actor.hash);
            let parameters = match &entry {
                Some(_) => Parameters::Reading,
                None => Parameters::Unknown("its map file was not found".to_string()),
            };
            Item {
                id,
                label: label.to_string(),
                entry,
                original: t,
                saved: t,
                now: t,
                parameters,
                exists_saved: true,
                exists_now: true,
                made: None,
                in_file: false,
            }
        });
        // The entry's map file may have been loaded again since, elsewhere.
        item.id = id;
        if let Some(e) = item.entry.clone() {
            self.open(&e.file, project);
            self.take_in_new(actor.hash, &e);
        }
        self.selected = Some(actor.hash);
        self.runtime = None;
        self.rail = None;
    }

    /// An entry of a map file loaded was selected: it gets its fields if the file is read, and is where the file is placed.
    fn take_in_new(&mut self, hash: u64, entry: &PlacedFile) {
        if matches!(self.items[&hash].parameters, Parameters::Reading) {
            self.take_in(&entry.file);
        }
        if self.items[&hash].in_file {
            self.place_loaded();
        } else {
            self.placements.insert(entry.file.clone(), entry.placed);
        }
    }

    /// Selects the entry `hash` where its map file is loaded. Returns the object the editor knows it by.
    pub fn select_entry(&mut self, hash: u64, project: &Project) -> Option<u64> {
        let id = live_edits::find(hash)?.0;
        let label = self.entry_label(hash).unwrap_or_default();
        self.select(id, &label, project);
        (self.selected == Some(hash)).then_some(id)
    }

    /// Selects the entry `hash` of the map file `file`, loaded or not, once the file is read. Returns the object the editor
    /// knows it by, where it is loaded.
    pub fn select_in_file(&mut self, file: &str, hash: u64, project: &Project) -> Option<u64> {
        if let Some(id) = self.select_entry(hash, project) {
            return Some(id);
        }
        if !self.items.contains_key(&hash) {
            let entry = self.map_file(file).ok()?.entries.get(&hash)?;
            let (label, parameters) = (entry.gyaml().to_string(), Parameters::Reading);
            // Where the file was placed when it was loaded before, if it was.
            let placed = self.placements.get(file).copied();
            let at = placed.map_or(entry.place(), |p| entry.place().in_world(&p));
            let item = Item {
                id: 0,
                label,
                entry: Some(PlacedFile { file: file.to_string(), placed: placed.unwrap_or(transform::IDENTITY) }),
                original: at,
                saved: at,
                now: at,
                parameters,
                exists_saved: true,
                exists_now: true,
                made: None,
                in_file: placed.is_none(),
            };
            self.items.insert(hash, item);
            self.take_in(file);
        }
        self.finish_drag();
        self.selected = Some(hash);
        self.runtime = None;
        self.rail = None;
        None
    }

    /// Selects an entry the document has, loaded or not. Whether it has it.
    pub fn select_known(&mut self, hash: u64, project: &Project) -> bool {
        let Some(file) = self.items.get(&hash).and_then(|i| i.entry.as_ref()).map(|e| e.file.clone()) else { return false };
        self.select_in_file(&file, hash, project);
        self.selected == Some(hash)
    }

    /// Puts the entries whose places are in their map files in the world, where the game has loaded the files since.
    fn place_loaded(&mut self) {
        let waiting: Vec<u64> = self.items.iter().filter(|(_, i)| i.in_file).map(|(&h, _)| h).collect();
        for hash in waiting {
            // A copy's file is its original's.
            let of = self.items[&hash].copy_of().unwrap_or(hash);
            let Some(entry) = banc_module::map_entry(of) else { continue };
            self.placed_at(hash, entry);
        }
    }

    /// The map file of the entry `hash`, whose places are in the file, is placed as `entry` says.
    fn placed_at(&mut self, hash: u64, entry: PlacedFile) {
        let Some(item) = self.items.get_mut(&hash).filter(|i| i.in_file) else { return };
        for t in [&mut item.original, &mut item.saved, &mut item.now] {
            *t = t.in_world(&entry.placed);
        }
        for change in self.changes.iter_mut().filter(|c| c.hash == hash) {
            if let What::Placement { before, after } = &mut change.what {
                (*before, *after) = (before.in_world(&entry.placed), after.in_world(&entry.placed));
            }
        }
        item.in_file = false;
        self.placements.insert(entry.file.clone(), entry.placed);
        item.entry = Some(entry);
        self.touch();
    }

    /// Nothing is selected any more.
    pub fn deselect(&mut self) {
        self.finish_drag();
        self.selected = None;
        self.runtime = None;
        self.rail = None;
    }

    /// The selected entry: its hash and item.
    pub fn runtime(&self) -> Option<u64> {
        self.runtime
    }

    /// The selected runtime actor is gone: nothing is selected.
    pub fn forget_runtime(&mut self, actor: u64) {
        if self.runtime == Some(actor) {
            self.runtime = None;
        }
    }

    pub fn select_runtime(&mut self, actor: u64) {
        self.finish_drag();
        self.selected = None;
        self.runtime = Some(actor);
        self.rail = None;
    }

    pub fn selected(&self) -> Option<(u64, &Item)> {
        let hash = self.selected?;
        Some((hash, self.items.get(&hash)?))
    }

    /// Places the entry `hash` somewhere else. With `drag`, calls until finish_drag are one change.
    pub fn set(&mut self, hash: u64, to: Transform, drag: bool) {
        let Some(item) = self.items.get(&hash) else { return };
        let before = item.now;
        let last = self.changes.last_mut().filter(|c| drag && self.dragging && c.hash == hash);
        if let Some(Change { what: What::Placement { after, .. }, .. }) = last {
            *after = to;
        } else {
            self.finish_drag();
            if before == to {
                return;
            }
            self.changed(hash, What::Placement { before, after: to });
        }
        self.dragging = drag;
        self.place(hash, to);
    }

    /// Changes one of the entry's parameters.
    pub fn set_parameter(&mut self, hash: u64, name: &str, to: Byml) {
        self.set_field(hash, name, Some(to));
    }

    /// Sets one of the entry's fields, adds it, or (None) takes it out of the entry.
    pub fn set_field(&mut self, hash: u64, name: &str, to: Option<Byml>) {
        self.finish_drag();
        let Some(Parameters::Read { now, .. }) = self.items.get(&hash).map(|i| &i.parameters) else { return };
        let before = now.get(name).cloned();
        if before == to {
            return;
        }
        // Typing on in the same field is one change.
        if self.done == self.changes.len() && !self.closed {
            if let Some(Change { hash: h, what: What::Parameter { name: n, after, .. } }) = self.changes.last_mut() {
                if *h == hash && n == name {
                    *after = to.clone();
                    self.put(hash, name, to);
                    return;
                }
            }
        }
        self.changed(hash, What::Parameter { name: name.to_string(), before, after: to.clone() });
        self.put(hash, name, to);
    }

    /// Adds a copy of the entry `hash` at the same place, in the same map file, and selects it. Returns its hash.
    pub fn duplicate(&mut self, hash: u64) -> Option<u64> {
        self.finish_drag();
        let item = self.items.get(&hash).filter(|i| i.exists_now)?;
        let copy = (0..).map(|n| new_hash(hash, n)).find(|h| !self.items.contains_key(h))?;
        // A copy of one not saved yet is made as that one is: its map file does not have it.
        let made = item.made.clone().filter(|_| !item.exists_saved).unwrap_or(Made::CopyOf(hash));
        let parameters = match (&item.parameters, &made) {
            (Parameters::Read { now, .. }, Made::New(_)) => Parameters::Read { saved: Fields::new(), now: map_file::renamed(now, hash, copy) },
            (Parameters::Read { now, .. }, _) => Parameters::Read { saved: now.clone(), now: now.clone() },
            _ => Parameters::Unknown("as the original's".to_string()),
        };
        let item = Item {
            id: 0,
            label: format!("copy of {}", item.label),
            entry: item.entry.clone(),
            original: item.now,
            saved: item.now,
            now: item.now,
            parameters,
            exists_saved: false,
            exists_now: false,
            made: Some(made),
            in_file: item.in_file,
        };
        self.items.insert(copy, item);
        self.changed(copy, What::Existence { after: true });
        self.exist(copy, true);
        Some(copy)
    }

    /// Adds an entry of the actor type `type_name` at `at`, in the map file `file`, and selects it. Returns its hash. The
    /// entry is what the game's map files have for an actor placed with no parameters: Phive's Placement holds its own hash.
    pub fn new_actor(&mut self, type_name: &str, at: Transform, file: PlacedFile, project: &Project) -> Option<u64> {
        self.finish_drag();
        let hash = (0..).map(|n| new_hash(0, n)).find(|h| !self.items.contains_key(h))?;
        let placement = Byml::Dict(BTreeMap::from([("ID".to_string(), Byml::U64(hash))]));
        let fields = Fields::from([("Phive".to_string(), Byml::Dict(BTreeMap::from([("Placement".to_string(), placement)])))]);
        self.open(&file.file, project);
        self.placements.insert(file.file.clone(), file.placed);
        let item = Item {
            id: 0,
            label: type_name.to_string(),
            entry: Some(file),
            original: at,
            saved: at,
            now: at,
            parameters: Parameters::Read { saved: Fields::new(), now: fields },
            exists_saved: false,
            exists_now: false,
            made: Some(Made::New(type_name.to_string())),
            in_file: false,
        };
        self.items.insert(hash, item);
        self.changed(hash, What::Existence { after: true });
        self.exist(hash, true);
        Some(hash)
    }

    /// Takes the entry `hash` out of its map file, and everything there that refers to it.
    pub fn remove(&mut self, hash: u64) {
        self.finish_drag();
        if self.items.get(&hash).is_some_and(|i| i.exists_now) {
            self.changed(hash, What::Existence { after: false });
            self.exist(hash, false);
        }
    }

    fn exist(&mut self, hash: u64, now: bool) {
        self.touch();
        if let Some(item) = self.items.get_mut(&hash) {
            item.exists_now = now;
        }
        self.show(hash);
        self.selected = Some(hash);
        self.runtime = None;
        self.rail = None;
    }

    /// Has the game show the entry as it is now.
    fn show(&self, hash: u64) {
        let Some(item) = self.items.get(&hash) else { return };
        let fields = match (&item.parameters, &item.made) {
            (Parameters::Read { now, .. }, Some(Made::New(_))) => now.clone(),
            _ => Fields::new(),
        };
        let moved = item.now != item.original || item.saved != item.original;
        let shown = Shown { exists: item.exists_now, place: item.place(), moved, made: item.made.clone(), file: item.entry.as_ref().map(|e| e.file.clone()), fields };
        let id = item.id;
        crate::profile::game_thread::post(move || live_edits::show(id, hash, shown));
    }

    fn changed(&mut self, hash: u64, what: What) {
        self.forget_undone();
        self.closed = false;
        self.changes.push(Change { hash, what });
        self.done += 1;
    }

    /// How many changes were made since the last call, but for a drag that goes on.
    pub fn take_made(&mut self) -> usize {
        if self.dragging {
            return 0;
        }
        let made = self.changes.len() - self.told;
        self.told = self.changes.len();
        made
    }

    /// Something else was changed: the last change is over.
    pub fn close_change(&mut self) {
        self.closed = true;
    }

    /// The changes taken back cannot be made again.
    pub fn forget_undone(&mut self) {
        self.changes.truncate(self.done);
        self.told = self.told.min(self.done);
    }

    /// Ends a drag: what changes next is a change of its own.
    pub fn finish_drag(&mut self) {
        let idle = |c: &Change| match &c.what {
            What::Placement { before, after } => before == after,
            What::Rails { before, after, .. } => before == after,
            _ => false,
        };
        if std::mem::take(&mut self.dragging) && self.changes.last().is_some_and(idle) {
            self.changes.pop();
            self.done -= 1;
        }
    }

    pub fn can_undo(&self) -> bool {
        self.done > 0
    }

    pub fn can_redo(&self) -> bool {
        self.done < self.changes.len()
    }

    /// Takes the last change back.
    pub fn undo(&mut self) {
        self.finish_drag();
        if !self.can_undo() {
            return;
        }
        self.done -= 1;
        let hash = self.changes[self.done].hash;
        match self.changes[self.done].what.clone() {
            What::Placement { before, .. } => self.place(hash, before),
            What::Parameter { name, before, .. } => self.put(hash, &name, before),
            What::Existence { after } => self.exist(hash, !after),
            What::Rails { file, before, .. } => self.put_rails(&file, before),
        }
        self.reselect(self.done);
    }

    /// Makes the last change taken back again.
    pub fn redo(&mut self) {
        self.finish_drag();
        if !self.can_redo() {
            return;
        }
        let hash = self.changes[self.done].hash;
        match self.changes[self.done].what.clone() {
            What::Placement { after, .. } => self.place(hash, after),
            What::Parameter { name, after, .. } => self.put(hash, &name, after),
            What::Existence { after } => self.exist(hash, after),
            What::Rails { file, after, .. } => self.put_rails(&file, after),
        }
        self.reselect(self.done);
        self.done += 1;
    }

    /// Selects what the change `i` changed: its entry, or its rail.
    fn reselect(&mut self, i: usize) {
        let hash = self.changes[i].hash;
        self.runtime = None;
        let What::Rails { file, .. } = &self.changes[i].what else {
            self.selected = Some(hash);
            self.rail = None;
            return;
        };
        let file = file.clone();
        let count = self.rail(&file, hash).map_or(0, |r| rails::points(r).len());
        let point = self.rail.as_ref().filter(|r| r.hash == hash && r.file == file).and_then(|r| r.point).filter(|&p| p < count);
        self.rail = Some(RailSelection { file, hash, point });
        self.selected = None;
    }

    fn place(&mut self, hash: u64, to: Transform) {
        self.touch();
        let Some(item) = self.items.get_mut(&hash) else { return };
        item.now = to;
        self.show(hash);
    }

    fn put(&mut self, hash: u64, name: &str, to: Option<Byml>) {
        self.touch();
        if let Some(Parameters::Read { now, .. }) = self.items.get_mut(&hash).map(|i| &mut i.parameters) {
            match to {
                Some(to) => now.insert(name.to_string(), to),
                None => now.remove(name),
            };
        }
    }

    /// Takes in what was read since.
    pub fn update(&mut self) {
        let read: Vec<String> = self.files.iter_mut().filter_map(|(file, f)| f.update().then(|| file.clone())).collect();
        for file in read {
            self.take_in(&file);
        }
        if self.items.values().any(|i| i.in_file) {
            let loads = banc_module::BancModule::instance().and_then(|m| m.placed_stamp());
            if loads != self.loads {
                self.loads = loads;
                self.place_loaded();
            }
        }
        for (&hash, item) in &mut self.items {
            if item.made.is_some() {
                // The game makes it a little later, and anew after it was removed; once saved it is in its map file.
                item.id = live_edits::added(hash).map_or(item.id, |p| p.0);
            }
        }
    }

    /// The map files the entries are in, each once.
    pub fn map_files(&self) -> Vec<&str> {
        let mut files: Vec<&str> = self.items.values().filter_map(|i| i.entry.as_ref()).map(|e| e.file.as_str()).collect();
        files.sort_unstable();
        files.dedup();
        files
    }

    /// The entries the mod does not have as they are now, by hash.
    pub fn changed_entries(&self) -> impl Iterator<Item = (u64, &Item)> {
        self.items.iter().filter(|(_, i)| i.changed()).map(|(&h, i)| (h, i))
    }

    pub fn holds(&self, hash: u64) -> bool {
        self.items.contains_key(&hash)
    }

    /// Whether the entry was added here and not saved.
    pub fn is_new(&self, hash: u64) -> bool {
        self.items.get(&hash).is_some_and(|i| !i.exists_saved)
    }

    /// Whether the entry's fields are known.
    pub fn fields_read(&self, hash: u64) -> bool {
        self.items.get(&hash).is_some_and(|i| matches!(i.parameters, Parameters::Read { .. }))
    }

    /// Has the entry as the mod has it again: there, in its place and with its fields.
    pub fn to_saved(&mut self, hash: u64) {
        self.finish_drag();
        let Some(item) = self.items.get(&hash).filter(|i| i.exists_saved) else { return };
        let (exists, saved) = (item.exists_now, item.saved);
        let fields: Vec<(String, Option<Byml>)> = match &item.parameters {
            Parameters::Read { saved, now } => {
                let names: std::collections::BTreeSet<&String> = saved.keys().chain(now.keys()).collect();
                names.into_iter().filter(|n| saved.get(*n) != now.get(*n)).map(|n| (n.clone(), saved.get(n).cloned())).collect()
            }
            _ => Vec::new(),
        };
        if !exists {
            self.changed(hash, What::Existence { after: true });
            self.exist(hash, true);
        }
        self.set(hash, saved, false);
        for (name, to) in fields {
            self.set_field(hash, &name, to);
        }
    }

    /// How many entries the mod does not have as they are now.
    pub fn unsaved(&self) -> usize {
        self.items.values().filter(|i| i.changed()).count() + self.rails.values().filter(|r| r.saved != r.now).count()
    }

    fn touch(&mut self) {
        self.touched = true;
        self.version += 1;
    }

    /// Whether something changed since the last call, but for a drag that goes on.
    pub fn take_touched(&mut self) -> bool {
        !self.dragging && std::mem::take(&mut self.touched)
    }

    /// `written`, a copy of this document, was saved: what it had is what the mod has now.
    pub fn saved_as(&mut self, written: &Document) {
        self.touch();
        self.items.retain(|_, i| i.exists_now || i.exists_saved);
        for (hash, w) in &written.items {
            let Some(item) = self.items.get_mut(hash) else { continue };
            item.saved = w.now;
            item.exists_saved = w.exists_now;
            if let (Parameters::Read { saved, .. }, Parameters::Read { now, .. }) = (&mut item.parameters, &w.parameters) {
                saved.clone_from(now);
            }
        }
        for (file, w) in &written.rails {
            if let Some(r) = self.rails.get_mut(file) {
                r.saved.clone_from(&w.now);
            }
        }
    }

    /// The mod has every entry as it is now.
    #[cfg(test)]
    pub fn saved(&mut self) {
        let written = self.clone();
        self.saved_as(&written);
    }
}

impl Item {
    pub fn copy_of(&self) -> Option<u64> {
        match self.made {
            Some(Made::CopyOf(hash)) => Some(hash),
            _ => None,
        }
    }

    pub fn new_type(&self) -> Option<&str> {
        match &self.made {
            Some(Made::New(name)) => Some(name),
            _ => None,
        }
    }

    pub fn place(&self) -> Place {
        Place { at: self.now, in_file: self.in_file }
    }

    /// Whether the mod does not have it as it is now.
    fn changed(&self) -> bool {
        if self.exists_now != self.exists_saved {
            return true;
        }
        self.exists_now
            && (self.now != self.saved || matches!(&self.parameters, Parameters::Read { saved, now } if saved != now))
    }
}

#[cfg(test)]
mod tests;
