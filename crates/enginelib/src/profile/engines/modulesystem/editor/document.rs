// What the editor has changed: every map entry it has touched, added or removed, the selected one, and the changes in order,
// for undo and redo. The windows show it and change entries through it; it has the game apply each change and stages them
// for a mod's copies of the map files.

use crate::profile::libs::sead::transform;
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use crate::profile::engines::modulesystem::engine::banc::banc_module::MapEntry;
use crate::profile::libs::sead::transform::Transform;
use crate::profile::engines::modulesystem::engine::banc::bcett;
use crate::profile::libs::byaml::byml::Byml;
use crate::profile::engines::modulesystem::engine::banc::links::{self, Area, Kind};
use crate::profile::engines::modulesystem::engine::banc::rails;
use crate::horizon::fs::mod_writer::{ModBuilder, Project};

/// A map entry the editor has shown: where it was then, where the mod has it, and where it is now.
#[derive(Clone)]
pub struct Item {
    /// The object the editor knows it by (objects::EditorObject::id).
    pub id: u64,
    pub label: String,
    pub entry: Option<MapEntry>,
    pub original: Transform,
    pub saved: Transform,
    pub now: Transform,
    pub parameters: Parameters,
    /// Whether the entry is in the mod's map file, and whether it is in the document now.
    pub exists_saved: bool,
    pub exists_now: bool,
    /// The entry a new one was copied from (in the same map file).
    pub copy_of: Option<u64>,
    /// The actor type of a new entry made from a type alone (it has no original).
    pub new_type: Option<String>,
}

/// A map entry's fields of its own, by name: all it holds but what names it (Hash, SRTHash, Gyaml) and its place
/// (Translate, Rotate, Scale), which the document keeps apart.
pub type Fields = BTreeMap<String, Byml>;

/// The fields that name an entry or place it.
pub(super) const NOT_FIELDS: [&str; 6] = ["Hash", "SRTHash", "Gyaml", "Translate", "Rotate", "Scale"];

/// What is known of a map entry's parameters: reading its map file takes a while.
pub enum Parameters {
    Reading(Receiver<Result<Fields, String>>),
    Read { saved: Fields, now: Fields },
    Unknown(String),
}

/// A copy knows what was read; what is still being read stays with the original.
impl Clone for Parameters {
    fn clone(&self) -> Self {
        match self {
            Parameters::Reading(_) => Parameters::Unknown("still being read".to_string()),
            Parameters::Read { saved, now } => Parameters::Read { saved: saved.clone(), now: now.clone() },
            Parameters::Unknown(e) => Parameters::Unknown(e.clone()),
        }
    }
}

/// What is known of a map file's entries, which links can name: reading it takes a while.
pub enum AreaRead {
    Reading(Receiver<Result<Area, String>>),
    Read(std::sync::Arc<Area>),
    Unknown(String),
}

impl Clone for AreaRead {
    fn clone(&self) -> Self {
        match self {
            AreaRead::Reading(_) => AreaRead::Unknown("still being read".to_string()),
            AreaRead::Read(a) => AreaRead::Read(a.clone()),
            AreaRead::Unknown(e) => AreaRead::Unknown(e.clone()),
        }
    }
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

/// A map file's Rails section the editor changed: as the mod has it, and as it is now.
#[derive(Clone)]
struct RailsItem {
    saved: Vec<Byml>,
    now: Vec<Byml>,
}

/// An end of a rail point's handle: its outgoing one (Control1), or the incoming one (Control1 mirrored through the point).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HandleEnd {
    Out,
    Back,
}

/// A rail: its map file and hash, and the point selected on it.
#[derive(Clone, PartialEq, Debug)]
pub struct RailSelection {
    pub file: String,
    pub hash: u64,
    pub point: Option<usize>,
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
    /// The last change is a drag that goes on: more of it extends that change.
    dragging: bool,
    /// Something changed since `take_touched`.
    touched: bool,
    /// The entries of the map files of the entries selected, by map file.
    areas: BTreeMap<String, AreaRead>,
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
        let Some(actor) = super::with(|b| b.placed_actor(id)).flatten() else {
            return;
        };
        self.finish_drag();
        let t = actor.transform;
        let item = self.items.entry(actor.hash).or_insert_with(|| {
            let entry = super::with(|b| b.map_entry(actor.hash)).flatten();
            let parameters = match &entry {
                Some(e) => read_parameters(project.clone(), e.file.clone(), actor.hash),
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
                copy_of: None,
                new_type: None,
            }
        });
        // The entry's map file may have been loaded again since, elsewhere.
        item.id = id;
        if let Some(e) = &item.entry {
            self.areas.entry(e.file.clone()).or_insert_with(|| read_area(project.clone(), e.file.clone()));
            self.placements.insert(e.file.clone(), e.placed);
        }
        self.selected = Some(actor.hash);
        self.runtime = None;
        self.rail = None;
    }

    /// Selects the entry `hash` where its map file is loaded. Returns the object the editor knows it by.
    pub fn select_entry(&mut self, hash: u64, project: &Project) -> Option<u64> {
        let id = super::with(|b| b.entry(hash)).flatten()?;
        let label = self.entry_label(hash).unwrap_or_default();
        self.select(id, &label, project);
        (self.selected == Some(hash)).then_some(id)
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
        if self.done == self.changes.len() {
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
        // A copy of a copy not saved yet is made from the entry in the file, as the first copy is.
        let from = item.copy_of.filter(|_| !item.exists_saved).unwrap_or(hash);
        let parameters = match &item.parameters {
            Parameters::Read { now, .. } => Parameters::Read { saved: now.clone(), now: now.clone() },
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
            copy_of: Some(from),
            new_type: None,
        };
        self.items.insert(copy, item);
        self.changed(copy, What::Existence { after: true });
        self.exist(copy, true);
        Some(copy)
    }

    /// Adds an entry of the actor type `type_name` at `at`, in the map file `file`, and selects it. Returns its hash. The
    /// entry is what the game's map files have for an actor placed with no parameters: Phive's Placement holds its own hash.
    pub fn new_actor(&mut self, type_name: &str, at: Transform, file: MapEntry, project: &Project) -> Option<u64> {
        self.finish_drag();
        let hash = (0..).map(|n| new_hash(0, n)).find(|h| !self.items.contains_key(h))?;
        let placement = Byml::Dict(BTreeMap::from([("ID".to_string(), Byml::U64(hash))]));
        let fields = Fields::from([("Phive".to_string(), Byml::Dict(BTreeMap::from([("Placement".to_string(), placement)])))]);
        self.areas.entry(file.file.clone()).or_insert_with(|| read_area(project.clone(), file.file.clone()));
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
            copy_of: None,
            new_type: Some(type_name.to_string()),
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
        self.touched = true;
        if let Some(item) = self.items.get_mut(&hash) {
            item.exists_now = now;
            let (from, at, new) = (item.copy_of, item.now, item.new_type.clone());
            let fields = match &item.parameters {
                Parameters::Read { now, .. } => now.clone(),
                _ => Fields::new(),
            };
            super::with(|b| match (now, from, new) {
                (false, _, _) => b.take_out_entry(hash),
                (true, Some(from), _) => b.add_entry(from, hash, at),
                (true, None, Some(name)) => b.add_new_entry(name, hash, at, fields),
                (true, None, None) => b.put_back_entry(hash),
            });
        }
        self.selected = Some(hash);
        self.runtime = None;
        self.rail = None;
    }

    fn changed(&mut self, hash: u64, what: What) {
        self.changes.truncate(self.done);
        self.changes.push(Change { hash, what });
        self.done += 1;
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
        self.touched = true;
        let Some(item) = self.items.get_mut(&hash) else { return };
        item.now = to;
        let id = item.id;
        super::with(|b| b.set_transform(id, hash, to));
    }

    fn put(&mut self, hash: u64, name: &str, to: Option<Byml>) {
        self.touched = true;
        if let Some(Parameters::Read { now, .. }) = self.items.get_mut(&hash).map(|i| &mut i.parameters) {
            match to {
                Some(to) => now.insert(name.to_string(), to),
                None => now.remove(name),
            };
        }
    }

    /// The entries of the map file `file`, as far as they are read.
    pub fn area(&self, file: &str) -> Result<&Area, &str> {
        match self.areas.get(file) {
            Some(AreaRead::Read(a)) => Ok(a),
            Some(AreaRead::Reading(_)) => Err("being read"),
            Some(AreaRead::Unknown(why)) => Err(why),
            None => Err("not read"),
        }
    }

    /// The links of the entry `hash` as they are now.
    pub fn links(&self, hash: u64) -> Option<Vec<Byml>> {
        self.records(hash, links::FIELD)
    }

    /// The records of the entry's field `field` (its links, its rails) as they are now.
    fn records(&self, hash: u64, field: &str) -> Option<Vec<Byml>> {
        match &self.items.get(&hash)?.parameters {
            Parameters::Read { now, .. } => Some(now.get(field).and_then(Byml::as_array).unwrap_or_default().to_vec()),
            _ => None,
        }
    }

    /// The rails the entry `hash` names, as it does now: records of its Rails field.
    pub fn rail_records(&self, hash: u64) -> Option<Vec<Byml>> {
        self.records(hash, rails::FIELD)
    }

    /// Has the entry `hash` name these rails; with none, it has no Rails field, as the game's files have it.
    pub fn set_rail_records(&mut self, hash: u64, to: Vec<Byml>) {
        self.set_field(hash, rails::FIELD, (!to.is_empty()).then_some(Byml::Array(to)));
    }

    /// Gives the entry `hash` these links; with none, it has no Links field, as the game's files have it.
    pub fn set_links(&mut self, hash: u64, to: Vec<Byml>) {
        self.set_field(hash, links::FIELD, (!to.is_empty()).then_some(Byml::Array(to)));
    }

    /// The entries of the map file `file` that are in it now (those added included, those removed not), with their
    /// actor type and the name events know them by: what a link can name.
    pub fn entries(&self, file: &str) -> Vec<(u64, String)> {
        let in_file = |i: &Item| i.entry.as_ref().is_some_and(|e| e.file == file);
        let label = |e: &links::Entry| match &e.name {
            Some(name) => format!("{} \"{name}\"", e.gyaml),
            None => e.gyaml.clone(),
        };
        let mut out: BTreeMap<u64, String> =
            self.area(file).map(|a| a.entries.iter().map(|(&h, e)| (h, label(e))).collect()).unwrap_or_default();
        for (&hash, item) in self.items.iter().filter(|(_, i)| in_file(i)) {
            if item.exists_now {
                out.entry(hash).or_insert_with(|| self.entry_label(hash).unwrap_or_else(|| item.label.clone()));
            } else {
                out.remove(&hash);
            }
        }
        out.into_iter().collect()
    }

    /// The actor type of the entry `hash`, from its map file, else from the entry it is a copy of.
    pub fn entry_label(&self, hash: u64) -> Option<String> {
        let item = self.items.get(&hash);
        let file = item.and_then(|i| i.entry.as_ref()).map(|e| e.file.as_str());
        let of = |h: u64| -> Option<String> {
            let areas = self.areas.values().filter_map(|a| match a {
                AreaRead::Read(a) => Some(&**a),
                _ => None,
            });
            let mut areas = areas.collect::<Vec<&Area>>();
            // Its own map file first.
            if let Some(Ok(own)) = file.map(|f| self.area(f)) {
                areas.insert(0, own);
            }
            areas.iter().find_map(|a| a.entries.get(&h)).map(|e| e.gyaml.clone())
        };
        of(hash).or_else(|| of(item?.copy_of?))
    }

    /// The links to the entry `hash` from the other entries of its map file, as they are now: (from, link).
    pub fn incoming(&self, hash: u64) -> Vec<(u64, Byml)> {
        let Some(file) = self.items.get(&hash).and_then(|i| i.entry.as_ref()).map(|e| e.file.as_str()) else { return Vec::new() };
        self.naming(file, links::FIELD, hash)
    }

    /// The logic groups that work on the entry `hash`, in the map files read (a group's entries may be in the map file
    /// beside its own).
    pub fn logic_groups(&self, hash: u64) -> Vec<&Byml> {
        let areas = self.areas.values().filter_map(|a| match a {
            AreaRead::Read(a) => Some(&a.groups),
            _ => None,
        });
        areas.flatten().filter(|g| links::group_members(g).iter().any(|m| m.0 == hash)).collect()
    }

    /// The entries of the map file `file` that name the rail `hash`, as they are now: (entry, record).
    pub fn rail_users(&self, file: &str, hash: u64) -> Vec<(u64, Byml)> {
        self.naming(file, rails::FIELD, hash)
    }

    /// The records of the field `field` (links, rails) of the entries of the map file `file` that name `hash`, as they are
    /// now: (entry, record).
    fn naming(&self, file: &str, field: &str, hash: u64) -> Vec<(u64, Byml)> {
        let area = self.area(file).ok();
        let in_file = |i: &Item| i.entry.as_ref().is_some_and(|e| e.file == file);
        let mut from: std::collections::BTreeSet<u64> = area.map(|a| a.entries.keys().copied().collect()).unwrap_or_default();
        for (&h, item) in self.items.iter().filter(|(_, i)| in_file(i)) {
            if item.exists_now {
                from.insert(h);
            } else {
                from.remove(&h);
            }
        }
        let mut out = Vec::new();
        for from in from {
            let now = match self.items.get(&from).map(|i| &i.parameters) {
                Some(Parameters::Read { now, .. }) => Some(now.get(field).and_then(Byml::as_array).unwrap_or_default()),
                _ => None,
            };
            let links = now.or_else(|| Some(records_of(area?.entries.get(&from)?, field))).unwrap_or_default();
            out.extend(links.iter().filter(|l| links::dst(l) == Some(hash)).map(|l| (from, l.clone())));
        }
        out
    }

    /// The kinds of link in the map files read, and in the entries as they are now.
    pub fn link_kinds(&self) -> Vec<Kind> {
        let mut kinds = std::collections::BTreeSet::new();
        for area in self.areas.values() {
            if let AreaRead::Read(a) = area {
                kinds.extend(a.kinds());
            }
        }
        for hash in self.items.keys() {
            kinds.extend(self.links(*hash).unwrap_or_default().iter().map(links::kind));
        }
        kinds.into_iter().collect()
    }

    /// The kinds of reference to a rail in the map files read, and in the entries as they are now.
    pub fn rail_kinds(&self) -> Vec<Kind> {
        let mut kinds = std::collections::BTreeSet::new();
        for area in self.areas.values() {
            if let AreaRead::Read(a) = area {
                kinds.extend(a.rail_kinds());
            }
        }
        for hash in self.items.keys() {
            kinds.extend(self.rail_records(*hash).unwrap_or_default().iter().map(links::kind));
        }
        kinds.into_iter().collect()
    }

    /// The rails of the map file `file` as they are now, once it is read.
    pub fn rails(&self, file: &str) -> Option<&[Byml]> {
        match self.rails.get(file) {
            Some(r) => Some(&r.now),
            None => self.area(file).ok().map(|a| a.rails.as_slice()),
        }
    }

    pub fn rail(&self, file: &str, hash: u64) -> Option<&Byml> {
        self.rails(file)?.iter().find(|r| rails::hash(r) == Some(hash))
    }

    /// The map files read whose rails can be shown, with where each is placed.
    pub fn rail_files(&self) -> Vec<(String, [f32; 12])> {
        self.areas.keys().chain(self.rails.keys()).map(|f| (f.clone(), self.placement(f))).collect::<BTreeMap<_, _>>().into_iter().collect()
    }

    /// Where the map file `file` is placed.
    pub fn placement(&self, file: &str) -> [f32; 12] {
        self.placements.get(file).copied().unwrap_or(transform::IDENTITY)
    }

    pub fn selected_rail(&self) -> Option<&RailSelection> {
        self.rail.as_ref()
    }

    /// Selects the rail `hash` of the map file `file`, and its point `point`.
    pub fn select_rail(&mut self, file: &str, hash: u64, point: Option<usize>) {
        self.finish_drag();
        self.rail_handle = None;
        self.rail = Some(RailSelection { file: file.to_string(), hash, point });
        self.selected = None;
        self.runtime = None;
    }

    /// Where the selected point is in the world, or its handle while the handle is what is moved.
    pub fn selected_point(&self) -> Option<[f32; 3]> {
        let RailSelection { file, hash, point } = self.rail.as_ref()?;
        let p = rails::points(self.rail(file, *hash)?).get((*point)?)?;
        let at = rails::position(p)?;
        let at = match self.rail_handle {
            None => at,
            Some(HandleEnd::Out) => rails::handle(p)?,
            Some(HandleEnd::Back) => {
                let out = rails::handle(p)?;
                std::array::from_fn(|k| 2.0 * at[k] - out[k])
            }
        };
        Some(transform::placed_at(&self.placement(file), at))
    }

    pub fn rail_handle(&self) -> Option<HandleEnd> {
        self.rail_handle
    }

    /// Makes an end of the selected point's handle what is moved, or the point (None).
    pub fn set_rail_handle(&mut self, end: Option<HandleEnd>) {
        self.finish_drag();
        self.rail_handle = end;
    }

    /// Gives the selected point a handle (Some) or takes it away (None, then the point is what is moved).
    pub fn set_point_handle(&mut self, add: bool) {
        let Some(RailSelection { file, hash, point: Some(i) }) = self.rail.clone() else { return };
        let Some(now) = self.rails(&file) else { return };
        let to = now.iter().map(|r| match rails::hash(r) == Some(hash) {
            true => rails::with_handle_at(r, i, if add { rails::new_handle(r, i) } else { None }),
            false => r.clone(),
        }).collect();
        self.set_rails(&file, hash, to, false);
        self.rail_handle = None;
    }

    /// The selected point and its handle's two ends (the incoming one mirrored), in the world, where it has a handle.
    pub fn selected_handle(&self) -> Option<[[f32; 3]; 3]> {
        let RailSelection { file, hash, point } = self.rail.as_ref()?;
        let p = rails::points(self.rail(file, *hash)?).get((*point)?)?;
        let (at, out) = (rails::position(p)?, rails::handle(p)?);
        let back: [f32; 3] = std::array::from_fn(|k| 2.0 * at[k] - out[k]);
        let placed = self.placement(file);
        Some([at, back, out].map(|v| transform::placed_at(&placed, v)))
    }

    /// Moves the selected point to `to` (in the world). With `drag`, calls until finish_drag are one change.
    pub fn move_point(&mut self, to: [f32; 3], drag: bool) {
        let Some(RailSelection { file, hash, point: Some(i) }) = self.rail.clone() else { return };
        let place = Transform { position: to, rotation: [0.0; 3], scale: [1.0; 3] };
        let Some(at) = place.relative_to(&self.placement(&file)) else { return };
        let Some(now) = self.rails(&file) else { return };
        let handle = self.rail_handle;
        let to = now.iter().map(|r| match (rails::hash(r) == Some(hash), handle) {
            (false, _) => r.clone(),
            (true, None) => rails::with_point_at(r, i, at.position),
            (true, Some(HandleEnd::Out)) => rails::with_handle_at(r, i, Some(at.position)),
            // The incoming end moved: the outgoing one is its mirror.
            (true, Some(HandleEnd::Back)) => match rails::points(r).get(i).and_then(rails::position) {
                Some(p) => rails::with_handle_at(r, i, Some(std::array::from_fn(|k| 2.0 * p[k] - at.position[k]))),
                None => r.clone(),
            },
        }).collect();
        self.set_rails(&file, hash, to, drag);
    }

    /// Adds a copy of the selected point right after it, at the same place, and selects it.
    pub fn add_point(&mut self) -> bool {
        let Some(RailSelection { file, hash, point: Some(i) }) = self.rail.clone() else { return false };
        let Some(now) = self.rails(&file) else { return false };
        // Point hashes are 64 random bits, as entries' are.
        let taken = |h: u64| now.iter().any(|r| rails::hash(r) == Some(h) || rails::points(r).iter().any(|p| rails::hash(p) == Some(h)));
        let Some(new) = (0..).map(|n| new_hash(hash, n)).find(|h| !taken(*h)) else { return false };
        let to = rails::with_point_added(now, hash, i, new);
        self.set_rails(&file, hash, to, false);
        self.rail = Some(RailSelection { file, hash, point: Some(i + 1) });
        true
    }

    /// Takes the selected point out of its rail; the one before it is selected.
    pub fn remove_point(&mut self) {
        let Some(RailSelection { file, hash, point: Some(i) }) = self.rail.clone() else { return };
        let Some(now) = self.rails(&file) else { return };
        let to = rails::with_point_removed(now, hash, i);
        let left = to.iter().find(|r| rails::hash(r) == Some(hash)).map_or(0, |r| rails::points(r).len());
        self.set_rails(&file, hash, to, false);
        self.rail = Some(RailSelection { file, hash, point: (left > 0).then(|| i.saturating_sub(1)) });
    }

    /// Gives the map file `file` these rails, as a change of the rail `hash`. With `drag`, calls until finish_drag are one
    /// change.
    fn set_rails(&mut self, file: &str, hash: u64, to: Vec<Byml>, drag: bool) {
        let Some(before) = self.rails(file).map(<[Byml]>::to_vec) else { return };
        let ours = |c: &Change| c.hash == hash && matches!(&c.what, What::Rails { file: f, .. } if f == file);
        let going = drag && self.dragging && self.done == self.changes.len() && self.changes.last().is_some_and(ours);
        if let Some(Change { what: What::Rails { after, .. }, .. }) = self.changes.last_mut().filter(|_| going) {
            after.clone_from(&to);
        } else {
            self.finish_drag();
            if before == to {
                return;
            }
            self.changed(hash, What::Rails { file: file.to_string(), before, after: to.clone() });
        }
        self.dragging = drag;
        self.put_rails(file, to);
    }

    fn put_rails(&mut self, file: &str, to: Vec<Byml>) {
        self.touched = true;
        if !self.rails.contains_key(file) {
            let saved = self.rails(file).map(<[Byml]>::to_vec).unwrap_or_default();
            self.rails.insert(file.to_string(), RailsItem { saved, now: Vec::new() });
        }
        if let Some(r) = self.rails.get_mut(file) {
            // Rails whose points moved: moved in the game's loaded rails too, which their users read next.
            let mgr = crate::profile::engines::modulesystem::engine::banc::rail_mgr::RailMgr::instance();
            for rail in to.iter().filter(|t| !r.now.contains(t) && !(r.now.is_empty() && r.saved.contains(t))) {
                if let (Some(mgr), Some(hash), Some(places)) = (mgr, rails::hash(rail), rails::places(rail)) {
                    if let Err(e) = mgr.set_points(hash, &places) {
                        println!("[editor] rail {hash:#018x} not moved in the game: {e}");
                    }
                }
            }
            r.now = to;
        }
    }

    /// Takes in what was read since.
    pub fn update(&mut self) {
        for area in self.areas.values_mut() {
            let AreaRead::Reading(result) = area else { continue };
            *area = match result.try_recv() {
                Ok(Ok(a)) => AreaRead::Read(std::sync::Arc::new(a)),
                Ok(Err(e)) => AreaRead::Unknown(e),
                Err(TryRecvError::Disconnected) => AreaRead::Unknown("not read".to_string()),
                Err(TryRecvError::Empty) => continue,
            };
        }
        for (&hash, item) in &mut self.items {
            if item.copy_of.is_some() || item.new_type.is_some() {
                // The game makes it a little later, and anew after it was removed; once saved it is in its map file.
                item.id = super::with(|b| b.added_entry(hash)).flatten().unwrap_or(item.id);
            }
            let Parameters::Reading(result) = &item.parameters else { continue };
            item.parameters = match result.try_recv() {
                Ok(Ok(d)) => Parameters::Read { saved: d.clone(), now: d },
                Ok(Err(e)) => Parameters::Unknown(e),
                Err(TryRecvError::Disconnected) => Parameters::Unknown("not read".to_string()),
                Err(TryRecvError::Empty) => continue,
            };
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

    /// The map files whose rails the mod does not have as they are now.
    pub fn changed_rails(&self) -> impl Iterator<Item = &str> {
        self.rails.iter().filter(|(_, r)| r.saved != r.now).map(|(f, _)| f.as_str())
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
    fn stage_baked(&self, staged: &mut ModBuilder, project: &Project) -> Result<(), String> {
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

    /// Whether something changed since the last call, but for a drag that goes on.
    pub fn take_touched(&mut self) -> bool {
        !self.dragging && std::mem::take(&mut self.touched)
    }

    /// What the mod does not have, to be taken in again by `unpack`.
    pub fn pack(&self) -> Byml {
        let items = self.items.iter().filter(|(_, i)| i.changed()).map(|(&hash, i)| i.pack(hash));
        let rails = self.rails.iter().filter(|(_, r)| r.saved != r.now).map(|(file, r)| {
            Byml::Dict(BTreeMap::from([
                ("RailsOf".to_string(), Byml::String(file.clone())),
                ("Placed".to_string(), Byml::Array(self.placement(file).map(Byml::F32).to_vec())),
                ("Saved".to_string(), Byml::Array(r.saved.clone())),
                ("Now".to_string(), Byml::Array(r.now.clone())),
            ]))
        });
        Byml::Array(items.chain(rails).collect())
    }

    /// Takes in what `pack` gave, and has the game show it. Returns how much of it there was.
    pub fn unpack(&mut self, packed: &Byml, project: &Project) -> usize {
        self.finish_drag();
        let mut items: Vec<(u64, Item)> =
            packed.as_array().unwrap_or_default().iter().filter_map(|b| Item::unpack(b, project)).collect();
        // What others are copies of comes first.
        items.sort_by_key(|(_, i)| i.copy_of.is_some());
        items.retain(|(hash, _)| !self.items.contains_key(hash));
        let mut count = items.len();
        for packed in packed.as_array().unwrap_or_default() {
            let Some(file) = packed.get("RailsOf").and_then(Byml::as_str) else { continue };
            let list = |key| packed.get(key).and_then(Byml::as_array).map(<[Byml]>::to_vec);
            let (Some(saved), Some(now)) = (list("Saved"), list("Now")) else { continue };
            if self.rails.contains_key(file) {
                continue;
            }
            if let Some(placed) = packed.get("Placed").and_then(floats) {
                self.placements.entry(file.to_string()).or_insert(placed);
            }
            self.rails.insert(file.to_string(), RailsItem { saved, now });
            count += 1;
        }
        for (hash, item) in items {
            let fields = match &item.parameters {
                Parameters::Read { now, .. } => now.clone(),
                _ => Fields::new(),
            };
            let new = item.new_type.clone().filter(|_| !item.exists_saved);
            super::with(|b| match (item.exists_now, item.copy_of.filter(|_| !item.exists_saved), new) {
                (false, _, _) => b.take_out_entry(hash),
                (true, Some(from), _) => b.add_entry(from, hash, item.now),
                (true, None, Some(name)) => b.add_new_entry(name, hash, item.now, fields),
                (true, None, None) => b.place_entry(hash, item.now),
            });
            self.items.insert(hash, item);
        }
        self.touched = true;
        count
    }

    /// `written`, a copy of this document, was saved: what it had is what the mod has now.
    pub fn saved_as(&mut self, written: &Document) {
        self.touched = true;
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

fn pack_transform(t: &Transform) -> Byml {
    Byml::Array([t.position, t.rotation, t.scale].concat().into_iter().map(Byml::F32).collect())
}

fn floats<const N: usize>(b: &Byml) -> Option<[f32; N]> {
    b.as_array()?.iter().map(Byml::as_f32).collect::<Option<Vec<_>>>()?.try_into().ok()
}

fn unpack_transform(b: &Byml) -> Option<Transform> {
    let [a, b, c, d, e, f, g, h, i] = floats(b)?;
    Some(Transform { position: [a, b, c], rotation: [d, e, f], scale: [g, h, i] })
}

impl Item {
    fn pack(&self, hash: u64) -> Byml {
        let mut d = BTreeMap::new();
        let mut set = |key: &str, value| d.insert(key.to_string(), value);
        set("Hash", Byml::U64(hash));
        set("Label", Byml::String(self.label.clone()));
        if let Some(e) = &self.entry {
            set("File", Byml::String(e.file.clone()));
            set("Placed", Byml::Array(e.placed.map(Byml::F32).to_vec()));
        }
        for (key, t) in [("Original", &self.original), ("Saved", &self.saved), ("Now", &self.now)] {
            set(key, pack_transform(t));
        }
        set("ExistsSaved", Byml::Bool(self.exists_saved));
        set("ExistsNow", Byml::Bool(self.exists_now));
        if let Some(from) = self.copy_of {
            set("CopyOf", Byml::U64(from));
        }
        if let Some(name) = &self.new_type {
            set("NewType", Byml::String(name.clone()));
        }
        if let Parameters::Read { saved, now } = &self.parameters {
            set("FieldsSaved", Byml::Dict(saved.clone()));
            set("FieldsNow", Byml::Dict(now.clone()));
        }
        Byml::Dict(d)
    }

    fn unpack(b: &Byml, project: &Project) -> Option<(u64, Item)> {
        let hash = |key| b.get(key).and_then(Byml::as_u64);
        let place = |key| b.get(key).and_then(unpack_transform);
        let flag = |key| b.get(key).map(|v| matches!(v, Byml::Bool(true)));
        let dict = |key| b.get(key).and_then(Byml::as_dict).cloned();
        // Older files kept only the Dynamic dictionary, as Parameters*.
        let fields = |key, older| {
            dict(key).or_else(|| dict(older).map(|d| Fields::from([("Dynamic".to_string(), Byml::Dict(d))])))
        };
        let of = hash("Hash")?;
        let entry = b.get("File").and_then(Byml::as_str).and_then(|file| {
            Some(MapEntry { file: file.to_string(), placed: b.get("Placed").and_then(floats)? })
        });
        let new_type = b.get("NewType").and_then(Byml::as_str).map(str::to_string);
        let parameters = match (fields("FieldsSaved", "ParametersSaved"), fields("FieldsNow", "ParametersNow"), &entry) {
            (Some(saved), Some(now), _) => Parameters::Read { saved, now },
            (_, _, Some(e)) if hash("CopyOf").is_none() && new_type.is_none() => read_parameters(project.clone(), e.file.clone(), of),
            _ => Parameters::Unknown("not known".to_string()),
        };
        let item = Item {
            id: 0,
            label: b.get("Label").and_then(Byml::as_str)?.to_string(),
            entry,
            original: place("Original")?,
            saved: place("Saved")?,
            now: place("Now")?,
            parameters,
            exists_saved: flag("ExistsSaved")?,
            exists_now: flag("ExistsNow")?,
            copy_of: hash("CopyOf"),
            new_type,
        };
        Some((of, item))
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

/// Reads the fields of the entry `hash` from its map file: the game does, with its tools.
fn read_parameters(project: Project, file: String, hash: u64) -> Parameters {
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
fn read_area(project: Project, file: String) -> AreaRead {
    let (done, result) = channel();
    crate::profile::game_thread::post(move || {
        let _ = done.send(bcett::open(&ModBuilder::default(), &project, &file).map(|doc| Area::of(&doc)));
    });
    AreaRead::Reading(result)
}

/// The entry `hash` of a map file.
fn find(doc: &mut Byml, hash: u64) -> Option<&mut BTreeMap<String, Byml>> {
    let Byml::Dict(root) = doc else { return None };
    let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return None };
    actors.iter_mut().find_map(|a| match a {
        Byml::Dict(d) if d.get("Hash").and_then(Byml::as_u64) == Some(hash) => Some(d),
        _ => None,
    })
}

/// Sets what `edit` changed in the map file's entry `hash`.
fn apply(doc: &mut Byml, hash: u64, edit: &Item) -> Result<(), &'static str> {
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
fn records_of<'a>(e: &'a links::Entry, field: &str) -> &'a [Byml] {
    if field == rails::FIELD { &e.rails } else { &e.links }
}

/// Gives a map file these rails; with none, it has no Rails section, as the game's files have it.
fn set_rails_section(doc: &mut Byml, to: &[Byml]) {
    let Byml::Dict(root) = doc else { return };
    if to.is_empty() {
        root.remove(rails::FIELD);
    } else {
        root.insert(rails::FIELD.to_string(), Byml::Array(to.to_vec()));
    }
}

/// The other file of a map file's area: an area's entries are split into a _Static and a _Dynamic file.
fn other_half(file: &str) -> Option<String> {
    if let Some(area) = file.strip_suffix("_Static.bcett.byml") {
        return Some(format!("{area}_Dynamic.bcett.byml"));
    }
    file.strip_suffix("_Dynamic.bcett.byml").map(|area| format!("{area}_Static.bcett.byml"))
}

/// A hash for a copy of the entry `from`: entry hashes are 64 random bits.
fn new_hash(from: u64, n: u64) -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(from);
    h.write_u64(n);
    h.finish()
}

/// Adds the new entry `hash` to a map file: a copy of the entry it was copied from, under its own hash, where it is placed.
fn add_copy(doc: &mut Byml, hash: u64, item: &Item) -> Result<(), &'static str> {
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
fn set_place(entry: &mut BTreeMap<String, Byml>, item: &Item) -> Result<(), &'static str> {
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
fn add_new(doc: &mut Byml, hash: u64, type_name: &str, item: &Item) -> Result<(), &'static str> {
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

fn rename(b: &mut Byml, from: u64, to: u64) {
    match b {
        Byml::U64(h) if *h == from => *h = to,
        Byml::Array(a) => a.iter_mut().for_each(|v| rename(v, from, to)),
        Byml::Dict(d) => d.values_mut().for_each(|v| rename(v, from, to)),
        _ => {}
    }
}

/// Takes the entry `hash` out of a map file, with what refers to it: links to and from it, references to it in AI groups,
/// and its place in groups of entries.
pub(super) fn remove_entry(doc: &mut Byml, hash: u64) {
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
fn drop_references(b: &mut Byml, hash: u64) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32) -> Transform {
        Transform { position: [x, 0.0, 0.0], rotation: [0.0; 3], scale: [1.0; 3] }
    }

    fn item(x: f32) -> Item {
        Item {
            id: 0,
            label: String::new(),
            entry: None,
            original: at(x),
            saved: at(x),
            now: at(x),
            parameters: Parameters::Unknown(String::new()),
            exists_saved: true,
            exists_now: true,
            copy_of: None,
            new_type: None,
        }
    }

    fn document() -> Document {
        Document { items: BTreeMap::from([(7, item(1.0)), (8, item(2.0))]), ..Default::default() }
    }

    fn x(d: &Document, hash: u64) -> f32 {
        d.items[&hash].now.position[0]
    }

    /// A reset after a save is a change to save: the entry goes back.
    #[test]
    fn a_reset_is_saved_too() {
        let mut entry = BTreeMap::new();
        entry.insert("Hash".to_string(), Byml::U64(7));
        let mut root = BTreeMap::new();
        root.insert("Actors".to_string(), Byml::Array(vec![Byml::Dict(entry)]));
        let mut doc = Byml::Dict(root);
        let read = |doc: &Byml| doc.get("Actors").unwrap().as_array().unwrap()[0].get("Translate").unwrap().as_array().unwrap()[0].as_f32();
        let mut edit = Item { now: at(5.0), ..item(1.0) };
        apply(&mut doc, 7, &edit).unwrap();
        assert_eq!(read(&doc), Some(5.0));
        (edit.saved, edit.now) = (edit.now, edit.original);
        apply(&mut doc, 7, &edit).unwrap();
        assert_eq!(read(&doc), Some(1.0));
        assert!(doc.get("Actors").unwrap().as_array().unwrap()[0].get("Scale").is_none(), "what did not change is left alone");
    }

    /// What was not saved comes through a file whole.
    #[test]
    fn unsaved_changes_are_taken_in_again() {
        let dynamic = |v| Fields::from([("Drop".to_string(), Byml::I32(v)), ("Id".to_string(), Byml::U64(1 << 60))]);
        let mut d = document();
        d.items.get_mut(&7).unwrap().parameters = Parameters::Read { saved: dynamic(1), now: dynamic(1) };
        d.items.get_mut(&7).unwrap().entry = Some(MapEntry { file: "Banc/A-1_Static.bcett.byml".into(), placed: transform::IDENTITY });
        assert!(!d.take_touched());
        d.set(7, at(5.0), true);
        assert!(!d.take_touched(), "not in the middle of a drag");
        d.set_parameter(7, "Drop", Byml::I32(2));
        let copy = d.duplicate(7).unwrap();
        d.set(copy, at(9.0), false);
        d.remove(8);
        assert!(d.take_touched() && !d.take_touched());

        let file = crate::profile::libs::byaml::byml::write(&d.pack());
        let packed = crate::profile::libs::byaml::byml::parse(&file).unwrap();
        let project = Project { romfs: Default::default(), dir: None };
        let mut again = Document::default();
        assert_eq!(again.unpack(&packed, &project), 3);
        assert_eq!(again.unsaved(), d.unsaved());
        for (hash, item) in &d.items {
            let other = &again.items[hash];
            assert_eq!((other.now, other.saved, other.original), (item.now, item.saved, item.original));
            assert_eq!((other.exists_now, other.exists_saved, other.copy_of), (item.exists_now, item.exists_saved, item.copy_of));
        }
        assert!(matches!(&again.items[&7].parameters, Parameters::Read { saved, now } if *saved == dynamic(1) && *now == dynamic(2)));
        assert_eq!(again.unpack(&packed, &project), 0, "what is there already stays");
    }

    #[test]
    fn a_drag_is_one_change() {
        let mut d = document();
        for v in [1.1, 1.2, 1.3] {
            d.set(7, at(v), true);
        }
        d.finish_drag();
        d.set(7, at(4.0), true);
        d.undo();
        assert_eq!(x(&d, 7), 1.3);
        d.undo();
        assert_eq!(x(&d, 7), 1.0);
        assert!(!d.can_undo());
        d.redo();
        assert_eq!(x(&d, 7), 1.3);
    }

    #[test]
    fn changes_of_several_entries_undo_in_order() {
        let mut d = document();
        d.set(7, at(5.0), true);
        d.set(8, at(6.0), true);
        d.undo();
        assert_eq!((x(&d, 7), x(&d, 8)), (5.0, 2.0));
        d.undo();
        assert_eq!((x(&d, 7), x(&d, 8)), (1.0, 2.0));
        assert_eq!(d.unsaved(), 0);
    }

    #[test]
    fn a_new_change_drops_what_was_undone() {
        let mut d = document();
        d.set(7, at(5.0), false);
        d.undo();
        d.set(8, at(9.0), false);
        assert!(!d.can_redo());
        d.undo();
        assert_eq!((x(&d, 7), x(&d, 8)), (1.0, 2.0));
    }

    #[test]
    fn parameters_undo_and_save() {
        let dynamic = |v| Byml::Dict(BTreeMap::from([("Drop".to_string(), Byml::I32(v)), ("Other".to_string(), Byml::Bool(true))]));
        let fields = |v| Fields::from([("Dynamic".to_string(), dynamic(v)), ("IsForceActive".to_string(), Byml::Bool(false))]);
        let mut d = document();
        d.items.get_mut(&7).unwrap().parameters = Parameters::Read { saved: fields(1), now: fields(1) };
        let drop = |d: &Document| match &d.items[&7].parameters {
            Parameters::Read { now, .. } => now["Dynamic"].clone(),
            _ => panic!(),
        };
        d.set(7, at(5.0), true);
        d.set_parameter(7, "Dynamic", dynamic(2));
        d.set_parameter(7, "Dynamic", dynamic(23));
        assert_eq!(d.unsaved(), 1);
        d.undo();
        assert_eq!((drop(&d), x(&d, 7)), (dynamic(1), 5.0));
        d.redo();
        assert_eq!(drop(&d), dynamic(23));

        let entry = BTreeMap::from([("Hash".to_string(), Byml::U64(7)), ("Dynamic".to_string(), dynamic(1))]);
        let mut doc = Byml::Dict(BTreeMap::from([("Actors".to_string(), Byml::Array(vec![Byml::Dict(entry)]))]));
        apply(&mut doc, 7, &d.items[&7]).unwrap();
        assert!(find(&mut doc, 7).unwrap().get("Dynamic") == Some(&dynamic(23)));
        assert!(find(&mut doc, 7).unwrap().get("IsForceActive").is_none(), "unchanged fields stay as the file has them");
        d.saved();
        assert_eq!(d.unsaved(), 0);
    }

    #[test]
    fn a_drag_back_to_its_start_is_no_change() {
        let mut d = document();
        d.set(7, at(5.0), true);
        d.set(7, at(1.0), true);
        d.finish_drag();
        assert!(!d.can_undo());
        d.set(7, at(1.0), false);
        assert!(!d.can_undo());
    }

    #[test]
    fn a_new_actor_is_added_to_its_map_file_with_its_own_hash() {
        let mut doc = Byml::Dict(BTreeMap::from([("Actors".to_string(), Byml::Array(Vec::new()))]));
        let placement = Byml::Dict(BTreeMap::from([("ID".to_string(), Byml::U64(9))]));
        let phive = Byml::Dict(BTreeMap::from([("Placement".to_string(), placement)]));
        let mut it = item(0.0);
        it.now = at(4.0);
        it.exists_saved = false;
        it.new_type = Some("Test_Actor".to_string());
        it.parameters = Parameters::Read { saved: Fields::new(), now: Fields::from([("Phive".to_string(), phive)]) };
        add_new(&mut doc, 9, "Test_Actor", &it).unwrap();
        assert_eq!(add_new(&mut doc, 9, "Test_Actor", &it), Err("has a hash already in"));
        let entry = find(&mut doc, 9).unwrap();
        assert_eq!(entry.get("Gyaml"), Some(&Byml::String("Test_Actor".to_string())));
        assert_eq!(entry.get("Translate"), Some(&Byml::Array(vec![Byml::F32(4.0), Byml::F32(0.0), Byml::F32(0.0)])));
        assert!(entry.contains_key("Phive") && !entry.contains_key("Scale"));
    }

    #[test]
    fn copies_and_removals_undo_and_save() {
        let mut d = document();
        let copy = d.duplicate(7).unwrap();
        assert_eq!((d.selected().map(|s| s.0), x(&d, copy), d.unsaved()), (Some(copy), 1.0, 1));
        d.remove(8);
        assert_eq!(d.unsaved(), 2);
        d.undo();
        d.undo();
        assert_eq!(d.unsaved(), 0, "a copy taken back is nothing to save");
        d.redo();
        assert!(d.items[&copy].exists_now);
        d.remove(copy);
        assert_eq!(d.unsaved(), 0);
        d.saved();
        assert!(!d.items.contains_key(&copy), "a copy removed before it was saved is forgotten");
        let copy = d.duplicate(7).unwrap();
        let second = d.duplicate(copy).unwrap();
        assert_eq!(d.items[&second].copy_of, Some(7), "a copy of an unsaved copy is made from the saved entry");
        d.saved();
        assert_eq!((d.items[&copy].exists_saved, d.unsaved()), (true, 0));
    }

    /// Links are added to an entry that had none, changed, taken out, undone, and saved: the field goes when the last
    /// link does, as the game's files leave it out.
    #[test]
    fn links_edit_and_save() {
        let reference = (Some("Reference".to_string()), Some("Reference".to_string()));
        let ride = (Some("Reference".to_string()), Some("Ride".to_string()));
        let mut d = document();
        d.items.get_mut(&7).unwrap().parameters = Parameters::Read { saved: Fields::new(), now: Fields::new() };
        d.items.get_mut(&8).unwrap().parameters = Parameters::Read { saved: Fields::new(), now: Fields::new() };
        let file = "Banc/A-1_Static.bcett.byml".to_string();
        for h in [7, 8] {
            d.items.get_mut(&h).unwrap().entry = Some(MapEntry { file: file.clone(), placed: transform::IDENTITY });
        }
        d.set_links(7, vec![links::record(7, 8, &reference)]);
        assert_eq!(d.links(7).unwrap().len(), 1);
        assert_eq!(d.incoming(8).iter().map(|l| l.0).collect::<Vec<_>>(), [7]);
        assert_eq!(d.link_kinds(), [reference.clone()]);
        let link = d.links(7).unwrap()[0].clone();
        d.set_links(7, vec![links::with_kind(&link, &ride)]);
        assert_eq!(links::kind(&d.links(7).unwrap()[0]), ride);

        let entry = |h: u64| Byml::Dict(BTreeMap::from([("Hash".to_string(), Byml::U64(h))]));
        let mut doc = Byml::Dict(BTreeMap::from([("Actors".to_string(), Byml::Array(vec![entry(7), entry(8)]))]));
        apply(&mut doc, 7, &d.items[&7]).unwrap();
        let written = find(&mut doc, 7).unwrap().get(links::FIELD).cloned().unwrap();
        assert_eq!(written, Byml::Array(vec![links::record(7, 8, &ride)]));
        d.saved();

        // A copy links to what the original links to, from itself.
        let copy = d.duplicate(7).unwrap();
        add_copy(&mut doc, copy, &d.items[&copy]).unwrap();
        let copied = find(&mut doc, copy).unwrap().get(links::FIELD).cloned().unwrap();
        assert_eq!(copied, Byml::Array(vec![links::record(copy, 8, &ride)]));
        d.undo();

        d.set_links(7, Vec::new());
        assert!(d.links(7).unwrap().is_empty() && d.incoming(8).is_empty());
        apply(&mut doc, 7, &d.items[&7]).unwrap();
        assert!(find(&mut doc, 7).unwrap().get(links::FIELD).is_none(), "no links, no field");
        d.undo();
        assert_eq!(d.links(7).unwrap(), [links::record(7, 8, &ride)]);
        assert_eq!(d.unsaved(), 0);
    }

    /// A rail's points are moved (a drag is one change), added and removed, undone, kept by the journal and saved; the
    /// entries naming the rail are found.
    #[test]
    fn rails_edit_and_save() {
        let file = "Banc/A-1_Static.bcett.byml";
        let point = |h: u64, x: f32| {
            Byml::Dict(BTreeMap::from([
                ("Hash".to_string(), Byml::U64(h)),
                ("Translate".to_string(), Byml::Array(vec![Byml::F32(x), Byml::F32(0.0), Byml::F32(0.0)])),
            ]))
        };
        let rail = Byml::Dict(BTreeMap::from([
            ("Hash".to_string(), Byml::U64(50)),
            ("IsClosed".to_string(), Byml::Bool(false)),
            ("Points".to_string(), Byml::Array(vec![point(51, 0.0), point(52, 1.0)])),
        ]));
        let guide = (None, Some("GuideRef".to_string()));
        let mut area = Area { rails: vec![rail.clone()], ..Default::default() };
        area.entries.insert(7, links::Entry { gyaml: "Enemy".to_string(), rails: vec![rails::record(50, &guide)], ..Default::default() });
        let mut d = document();
        d.areas.insert(file.to_string(), AreaRead::Read(std::sync::Arc::new(area)));
        // Placed a hundred metres along x.
        let mut placed = transform::IDENTITY;
        placed[3] = 100.0;
        d.placements.insert(file.to_string(), placed);
        assert_eq!(d.rail_users(file, 50).iter().map(|u| u.0).collect::<Vec<_>>(), [7]);
        assert_eq!(d.rail_kinds(), [guide]);

        d.select_rail(file, 50, Some(1));
        assert_eq!(d.selected_point(), Some([101.0, 0.0, 0.0]));
        for x in [102.0, 103.0, 104.0] {
            d.move_point([x, 0.0, 0.0], true);
        }
        d.finish_drag();
        assert_eq!((d.selected_point(), d.unsaved(), d.changes.len()), (Some([104.0, 0.0, 0.0]), 1, 1));
        assert!(d.add_point());
        assert_eq!(d.selected_rail().and_then(|r| r.point), Some(2));
        assert_eq!(rails::points(d.rail(file, 50).unwrap()).len(), 3);
        d.remove_point();
        d.select_rail(file, 50, Some(0));
        d.remove_point();
        assert_eq!(rails::points(d.rail(file, 50).unwrap()).len(), 1);
        d.undo();
        d.undo();
        assert_eq!(rails::points(d.rail(file, 50).unwrap()).len(), 3);
        assert_eq!(d.selected().map(|s| s.0), None, "undoing a rail's change selects the rail");
        assert_eq!(d.selected_rail().map(|r| r.hash), Some(50));
        d.undo();

        // Kept by the journal, and taken in again.
        let packed = crate::profile::libs::byaml::byml::parse(&crate::profile::libs::byaml::byml::write(&d.pack())).unwrap();
        let mut again = Document::default();
        assert_eq!(again.unpack(&packed, &Project { romfs: Default::default(), dir: None }), 1);
        assert_eq!(again.rails(file), d.rails(file));
        assert_eq!(again.placement(file), placed);

        // Saved: the map file's Rails section as it is now.
        let mut doc = Byml::Dict(BTreeMap::from([("Rails".to_string(), Byml::Array(vec![rail.clone()]))]));
        set_rails_section(&mut doc, d.rails(file).unwrap());
        let moved = rails::points(&doc.get("Rails").and_then(Byml::as_array).unwrap()[0])[1].clone();
        assert_eq!(rails::position(&moved), Some([4.0, 0.0, 0.0]));
        d.saved();
        assert_eq!(d.unsaved(), 0);
        d.select_rail(file, 50, Some(1));
        d.undo();
        assert_eq!((d.selected_point(), d.unsaved()), (Some([101.0, 0.0, 0.0]), 1));
        set_rails_section(&mut doc, &[]);
        assert!(doc.get("Rails").is_none(), "no rails, no section");
    }

    /// The number of times `hash` is anywhere in `b`.
    fn mentions(b: &Byml, hash: u64) -> usize {
        match b {
            Byml::U64(h) => usize::from(*h == hash),
            Byml::Array(a) => a.iter().map(|v| mentions(v, hash)).sum(),
            Byml::Dict(d) => d.values().map(|v| mentions(v, hash)).sum(),
            _ => 0,
        }
    }

    fn actors(doc: &Byml) -> &[Byml] {
        doc.get("Actors").and_then(Byml::as_array).unwrap()
    }

    fn hash_of(entry: &Byml) -> u64 {
        entry.get("Hash").and_then(Byml::as_u64).unwrap()
    }

}
