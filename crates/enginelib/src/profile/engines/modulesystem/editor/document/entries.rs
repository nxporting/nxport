// The map files of the entries selected, as far as the editor has read them: their entries, and what names what (links,
// logic groups, rails).

use super::*;
use crate::profile::engines::modulesystem::engine::banc::map_file::MapEntry;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// A map file as far as it is read: reading it takes a while.
#[derive(Default)]
pub(super) struct FileRead {
    now: Option<Result<Arc<MapFile>, String>>,
    reading: Option<Receiver<Result<MapFile, String>>>,
}

/// A copy knows what was read; what is still being read stays with the original.
impl Clone for FileRead {
    fn clone(&self) -> Self {
        FileRead { now: self.now.clone(), reading: None }
    }
}

impl FileRead {
    #[cfg(test)]
    pub(super) fn of(file: MapFile) -> Self {
        FileRead { now: Some(Ok(Arc::new(file))), reading: None }
    }

    /// Has the game read the map file, with its tools.
    fn read(&mut self, file: &str, project: &Project) {
        let (done, result) = channel();
        let (file, project) = (file.to_string(), project.clone());
        crate::profile::game_thread::post(move || {
            let _ = done.send(bcett::open(&ModBuilder::default(), &project, &file).map(MapFile::of));
        });
        self.reading = Some(result);
    }

    /// Takes in what was read since. Whether something was.
    pub(super) fn update(&mut self) -> bool {
        let Some(reading) = &self.reading else { return false };
        self.now = Some(match reading.try_recv() {
            Ok(read) => read.map(Arc::new),
            Err(TryRecvError::Disconnected) => Err("not read".to_string()),
            Err(TryRecvError::Empty) => return false,
        });
        self.reading = None;
        true
    }
}

impl Document {
    /// Has the map file `file` read, if it is not.
    pub fn open(&mut self, file: &str, project: &Project) {
        let read = self.files.entry(file.to_string()).or_default();
        if read.reading.is_none() && !matches!(read.now, Some(Ok(_))) {
            read.read(file, project);
        }
    }

    /// Has the map files `saved` names read again.
    pub fn read_again(&mut self, saved: &dyn Fn(&str) -> bool, project: &Project) {
        for (file, read) in self.files.iter_mut().filter(|(f, _)| saved(f)) {
            read.read(file, project);
        }
    }

    /// The map file `file`, as far as it is read.
    pub fn map_file(&self, file: &str) -> Result<&MapFile, &str> {
        match self.files.get(file) {
            Some(FileRead { now: Some(Ok(f)), .. }) => Ok(f),
            Some(FileRead { now: Some(Err(why)), .. }) => Err(why),
            Some(_) => Err("being read"),
            None => Err("not read"),
        }
    }

    /// The map files read.
    fn read_files(&self) -> impl Iterator<Item = &MapFile> {
        self.files.values().filter_map(|f| f.now.as_ref()?.as_ref().ok().map(|f| &**f))
    }

    /// The map file `file` was read: its entries in the document have the fields it has, but for what was changed here.
    pub(super) fn take_in(&mut self, file: &str) {
        let Some(read) = self.files.get(file).and_then(|f| f.now.clone()) else { return };
        self.version += 1;
        for (hash, item) in self.items.iter_mut().filter(|(_, i)| i.exists_saved && i.entry.as_ref().is_some_and(|e| e.file == file)) {
            let fields = read.as_ref().map_err(String::clone).and_then(|f| {
                let entry = f.entries.get(hash).ok_or_else(|| format!("it is not in {file}"))?;
                Ok(entry.0.iter().filter(|(k, _)| !NOT_FIELDS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect::<Fields>())
            });
            item.parameters = match (fields, &item.parameters) {
                (Ok(f), Parameters::Read { saved, now }) if saved != now => Parameters::Read { saved: f, now: now.clone() },
                (Ok(f), _) => Parameters::Read { saved: f.clone(), now: f },
                (Err(_), Parameters::Read { .. }) => continue,
                (Err(why), _) => Parameters::Unknown(why),
            };
        }
    }

    /// Counts the changes made and the files read.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The links of the entry `hash` as they are now.
    pub fn links(&self, hash: u64) -> Option<Vec<Byml>> {
        self.records(hash, links::FIELD)
    }

    /// The records of the entry's field `field` (its links, its rails) as they are now.
    pub(super) fn records(&self, hash: u64, field: &str) -> Option<Vec<Byml>> {
        match &self.items.get(&hash)?.parameters {
            Parameters::Read { now, .. } => Some(now.get(field).and_then(Byml::as_array).unwrap_or_default().to_vec()),
            _ => None,
        }
    }

    /// Gives the entry `hash` these links; with none, it has no Links field, as the game's files have it.
    pub fn set_links(&mut self, hash: u64, to: Vec<Byml>) {
        self.set_field(hash, links::FIELD, (!to.is_empty()).then_some(Byml::Array(to)));
    }

    /// The entries of the map file `file` that are in it now (those added included, those removed not), with their
    /// actor type and the name events know them by: what a link can name.
    pub fn entries(&self, file: &str) -> Vec<(u64, String)> {
        let in_file = |i: &Item| i.entry.as_ref().is_some_and(|e| e.file == file);
        let label = |e: &MapEntry| match e.name() {
            Some(name) => format!("{} \"{name}\"", e.gyaml()),
            None => e.gyaml().to_string(),
        };
        let mut out: BTreeMap<u64, String> =
            self.map_file(file).map(|a| a.entries.iter().map(|(&h, e)| (h, label(e))).collect()).unwrap_or_default();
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
            // Its own map file first.
            let own = file.and_then(|f| self.map_file(f).ok());
            own.into_iter().chain(self.read_files()).find_map(|f| f.entries.get(&h)).map(|e| e.gyaml().to_string())
        };
        of(hash).or_else(|| of(item?.copy_of()?))
    }

    /// The links to the entry `hash` from the other entries of its map file, as they are now: (from, link).
    pub fn incoming(&self, hash: u64) -> Vec<(u64, Byml)> {
        let Some(file) = self.items.get(&hash).and_then(|i| i.entry.as_ref()).map(|e| e.file.as_str()) else { return Vec::new() };
        self.naming(file, links::FIELD, hash)
    }

    /// The logic groups that work on the entry `hash`, in the map files read (a group's entries may be in the map file
    /// beside its own).
    pub fn logic_groups(&self, hash: u64) -> Vec<&Byml> {
        self.read_files().flat_map(|f| &f.groups).filter(|g| links::group_members(g).iter().any(|m| m.0 == hash)).collect()
    }

    /// The entries of the map file `file` that name the rail `hash`, as they are now: (entry, record).
    pub fn rail_users(&self, file: &str, hash: u64) -> Vec<(u64, Byml)> {
        self.naming(file, rails::FIELD, hash)
    }

    /// The records of the field `field` (links, rails) of the entries of the map file `file` that name `hash`, as they are
    /// now: (entry, record).
    pub(super) fn naming(&self, file: &str, field: &str, hash: u64) -> Vec<(u64, Byml)> {
        let read = self.map_file(file).ok();
        let in_file = |i: &Item| i.entry.as_ref().is_some_and(|e| e.file == file);
        let mut from: std::collections::BTreeSet<u64> = read.map(|a| a.entries.keys().copied().collect()).unwrap_or_default();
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
            let links = now.or_else(|| Some(read?.entries.get(&from)?.records(field))).unwrap_or_default();
            out.extend(links.iter().filter(|l| links::dst(l) == Some(hash)).map(|l| (from, l.clone())));
        }
        out
    }

    /// The kinds of link in the map files read, and in the entries as they are now.
    pub fn link_kinds(&self) -> Vec<Kind> {
        self.kinds(links::FIELD)
    }

    /// The kinds of record of the field `field` (links, rails) in the map files read, and in the entries as they are now.
    pub(super) fn kinds(&self, field: &str) -> Vec<Kind> {
        let mut kinds: std::collections::BTreeSet<Kind> = self.read_files().flat_map(|f| f.kinds(field)).collect();
        for hash in self.items.keys() {
            kinds.extend(self.records(*hash, field).unwrap_or_default().iter().map(links::kind));
        }
        kinds.into_iter().collect()
    }
}
