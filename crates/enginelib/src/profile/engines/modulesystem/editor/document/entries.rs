// The map files of the entries selected, as far as the editor has read them: their entries, and what names what (links,
// logic groups, rails).

use super::*;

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

impl Document {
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
    pub(super) fn naming(&self, file: &str, field: &str, hash: u64) -> Vec<(u64, Byml)> {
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
}
