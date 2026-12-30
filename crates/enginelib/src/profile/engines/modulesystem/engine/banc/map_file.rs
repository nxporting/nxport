// A map file (Banc/<field>/<area>_Static or _Dynamic, a scene's one file): its entries, rails and logic groups. An entry is
// kept as the file has it, whatever it holds; what the editor reads of it is got from there.

use std::collections::{BTreeMap, BTreeSet};

use super::links::{self, Kind};
use super::rails;
use crate::profile::libs::byaml::byml::Byml;
use crate::profile::libs::sead::math::transform::Transform;

/// A map entry's fields, by name.
pub type Fields = BTreeMap<String, Byml>;

/// An entry of a map file.
#[derive(Clone, Default)]
pub struct MapEntry(pub Fields);

impl MapEntry {
    /// Its actor type.
    pub fn gyaml(&self) -> &str {
        self.0.get("Gyaml").and_then(Byml::as_str).unwrap_or_default()
    }

    /// The name events find it by, if it has one.
    pub fn name(&self) -> Option<&str> {
        self.0.get("Name").and_then(Byml::as_str)
    }

    /// The records of its field `field` (its links, the rails it goes by).
    pub fn records(&self, field: &str) -> &[Byml] {
        self.0.get(field).and_then(Byml::as_array).unwrap_or_default()
    }

    /// Where the file has it. The game's files leave out a rotation of zero and a scale of one.
    pub fn place(&self) -> Transform {
        let vector = |key: &str, default: f32| {
            let read = || -> Option<[f32; 3]> { self.0.get(key)?.as_array()?.iter().map(Byml::as_f32).collect::<Option<Vec<_>>>()?.try_into().ok() };
            read().unwrap_or([default; 3])
        };
        Transform { position: vector("Translate", 0.0), rotation: vector("Rotate", 0.0), scale: vector("Scale", 1.0) }
    }
}

/// A map file as read.
#[derive(Clone, Default)]
pub struct MapFile {
    /// By hash.
    pub entries: BTreeMap<u64, MapEntry>,
    pub rails: Vec<Byml>,
    pub groups: Vec<Byml>,
}

impl MapFile {
    pub fn of(doc: Byml) -> MapFile {
        let Byml::Dict(mut root) = doc else { return MapFile::default() };
        let mut list = |key: &str| match root.remove(key) {
            Some(Byml::Array(a)) => a,
            _ => Vec::new(),
        };
        let entries = list("Actors")
            .into_iter()
            .filter_map(|a| match a {
                Byml::Dict(d) => Some((d.get("Hash").and_then(Byml::as_u64)?, MapEntry(d))),
                _ => None,
            })
            .collect();
        MapFile { entries, rails: list(rails::FIELD), groups: list(links::GROUPS) }
    }

    /// The kinds of link its entries have (links::FIELD), or of reference to a rail (rails::FIELD).
    pub fn kinds(&self, field: &str) -> BTreeSet<Kind> {
        self.entries.values().flat_map(|e| e.records(field).iter().map(links::kind)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Byml {
        Byml::String(t.to_string())
    }

    fn entry(hash: u64, gyaml: &str, links: Vec<Byml>) -> Byml {
        let mut d = Fields::from([("Hash".to_string(), Byml::U64(hash)), ("Gyaml".to_string(), text(gyaml))]);
        if !links.is_empty() {
            d.insert(links::FIELD.to_string(), Byml::Array(links));
        }
        Byml::Dict(d)
    }

    #[test]
    fn a_map_file_knows_its_entries_and_kinds() {
        let reference = (Some("Reference".to_string()), Some("Ride".to_string()));
        let own = (Some("NoticeLumbered".to_string()), Some("NoticeLumbered".to_string()));
        let group = Byml::Dict(BTreeMap::from([("Logic".to_string(), text("Logic/a.ain"))]));
        let file = MapFile::of(Byml::Dict(BTreeMap::from([
            (
                "Actors".to_string(),
                Byml::Array(vec![entry(1, "Obj_Tree", vec![links::record(1, 2, &own)]), entry(2, "Item_Fruit", vec![links::record(2, 1, &reference)])]),
            ),
            (links::GROUPS.to_string(), Byml::Array(vec![group])),
        ])));
        assert_eq!((file.entries[&1].gyaml(), file.entries[&1].name(), file.groups.len()), ("Obj_Tree", None, 1));
        assert_eq!(file.entries[&2].records(links::FIELD).iter().map(links::dst).collect::<Vec<_>>(), [Some(1)]);
        assert_eq!(file.kinds(links::FIELD), BTreeSet::from([reference, own]));
    }

    #[test]
    fn a_place_left_out_is_the_files_default() {
        let at = MapEntry(Fields::from([("Translate".to_string(), Byml::Array(vec![Byml::F32(1.0), Byml::F32(2.0), Byml::F32(3.0)]))])).place();
        assert_eq!((at.position, at.rotation, at.scale), ([1.0, 2.0, 3.0], [0.0; 3], [1.0; 3]));
    }
}
