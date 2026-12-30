// A map entry's links: the records of its Links field, each naming another entry of the same map file (Dst) from the
// entry itself (Src), by the link's name (Name) and the class of its record (Gyaml: Reference for a link known by its
// name alone, else a class of its own, which the link is named after). The map file's entries are what links can name.
// An entry's references to rails (rails.rs) are records of the same shape, kinds alike.

use std::collections::{BTreeMap, BTreeSet};

use crate::profile::libs::byaml::byml::Byml;

/// The field of a map entry that holds its links.
pub const FIELD: &str = "Links";

/// The field of a map file that holds its logic groups: each a logic graph (Logic, or Meta for the AI of a group of
/// enemies) and the entries it works on (References: an entry's hash, and what the graph calls it).
pub const GROUPS: &str = "AiGroups";

/// What a link is: its record's class (Gyaml) and its name (Name), either of which a record may leave out.
pub type Kind = (Option<String>, Option<String>);

/// An entry of a map file, as links show it.
#[derive(Clone, Default)]
pub struct Entry {
    /// Its actor type.
    pub gyaml: String,
    /// The name events find it by, if it has one.
    pub name: Option<String>,
    pub links: Vec<Byml>,
    /// The records of the rails it goes by (rails::FIELD).
    pub rails: Vec<Byml>,
}

/// The entries of a map file, and its rails (rails.rs).
#[derive(Clone, Default)]
pub struct Area {
    pub entries: BTreeMap<u64, Entry>,
    pub rails: Vec<Byml>,
    pub groups: Vec<Byml>,
}

impl Area {
    pub fn of(doc: &Byml) -> Area {
        let actors = doc.get("Actors").and_then(Byml::as_array).unwrap_or_default();
        let entries = actors
            .iter()
            .filter_map(|a| {
                let hash = a.get("Hash").and_then(Byml::as_u64)?;
                let entry = Entry {
                    gyaml: a.get("Gyaml").and_then(Byml::as_str).unwrap_or_default().to_string(),
                    name: a.get("Name").and_then(Byml::as_str).map(str::to_string),
                    links: a.get(FIELD).and_then(Byml::as_array).unwrap_or_default().to_vec(),
                    rails: a.get(crate::profile::engines::modulesystem::engine::banc::rails::FIELD).and_then(Byml::as_array).unwrap_or_default().to_vec(),
                };
                Some((hash, entry))
            })
            .collect();
        let rails = doc.get(crate::profile::engines::modulesystem::engine::banc::rails::FIELD).and_then(Byml::as_array).unwrap_or_default().to_vec();
        let groups = doc.get(GROUPS).and_then(Byml::as_array).unwrap_or_default().to_vec();
        Area { entries, rails, groups }
    }

    /// The kinds of link its entries have.
    pub fn kinds(&self) -> BTreeSet<Kind> {
        self.entries.values().flat_map(|e| e.links.iter().map(kind)).collect()
    }

    /// The kinds of reference to a rail its entries have.
    pub fn rail_kinds(&self) -> BTreeSet<Kind> {
        self.entries.values().flat_map(|e| e.rails.iter().map(kind)).collect()
    }
}

/// The graphs a logic group runs.
pub fn group_graphs(group: &Byml) -> Vec<&str> {
    ["Logic", "Meta"].into_iter().filter_map(|k| group.get(k).and_then(Byml::as_str)).collect()
}

/// The file of a logic graph a map file names by its source: in binary, in the source's top folder without those below.
pub fn graph_file(source: &str) -> String {
    let name = source.rsplit('/').next().unwrap_or(source);
    match source.split_once('/') {
        Some((top, _)) => format!("{top}/{name}b"),
        None => format!("{name}b"),
    }
}

/// The entries a logic group works on, each with what its graph calls it.
pub fn group_members(group: &Byml) -> Vec<(u64, &str)> {
    let references = group.get("References").and_then(Byml::as_array).unwrap_or_default();
    let member = |r: &'_ Byml| r.get("Reference").and_then(Byml::as_u64);
    references.iter().filter_map(|r| Some((member(r)?, r.get("Id").and_then(Byml::as_str).unwrap_or_default()))).collect()
}

/// The entry a link names.
pub fn dst(link: &Byml) -> Option<u64> {
    link.get("Dst").and_then(Byml::as_u64)
}

pub fn kind(link: &Byml) -> Kind {
    let text = |key| link.get(key).and_then(Byml::as_str).map(str::to_string);
    (text("Gyaml"), text("Name"))
}

/// How a kind of link reads: its name, and its record's class where that is not the name.
pub fn kind_label((gyaml, name): &Kind) -> String {
    match (gyaml, name) {
        (Some(g), Some(n)) if g == n => n.clone(),
        (Some(g), Some(n)) => format!("{n} ({g})"),
        (None, Some(n)) => format!("{n} (no Gyaml)"),
        (Some(g), None) => format!("({g}, no Name)"),
        (None, None) => "(unnamed)".to_string(),
    }
}

/// A link of the entry `src` to the entry `dst`.
pub fn record(src: u64, dst: u64, (gyaml, name): &Kind) -> Byml {
    let mut d = BTreeMap::from([("Dst".to_string(), Byml::U64(dst)), ("Src".to_string(), Byml::U64(src))]);
    if let Some(g) = gyaml {
        d.insert("Gyaml".to_string(), Byml::String(g.clone()));
    }
    if let Some(n) = name {
        d.insert("Name".to_string(), Byml::String(n.clone()));
    }
    Byml::Dict(d)
}

/// `link` naming the entry `to` instead.
pub fn with_dst(link: &Byml, to: u64) -> Byml {
    let mut link = link.clone();
    if let Byml::Dict(d) = &mut link {
        d.insert("Dst".to_string(), Byml::U64(to));
    }
    link
}

/// `link` of the kind `to` instead; what else it holds stays.
pub fn with_kind(link: &Byml, (gyaml, name): &Kind) -> Byml {
    let mut link = link.clone();
    if let Byml::Dict(d) = &mut link {
        for (key, value) in [("Gyaml", gyaml), ("Name", name)] {
            match value {
                Some(v) => d.insert(key.to_string(), Byml::String(v.clone())),
                None => d.remove(key),
            };
        }
    }
    link
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(hash: u64, gyaml: &str, links: Vec<Byml>) -> Byml {
        let mut d = BTreeMap::from([("Hash".to_string(), Byml::U64(hash)), ("Gyaml".to_string(), Byml::String(gyaml.into()))]);
        if !links.is_empty() {
            d.insert(FIELD.to_string(), Byml::Array(links));
        }
        Byml::Dict(d)
    }

    #[test]
    fn a_logic_group_names_its_graph_and_members() {
        let text = |t: &str| Byml::String(t.to_string());
        let member = |h: u64, id: &str| Byml::Dict(BTreeMap::from([("Reference".to_string(), Byml::U64(h)), ("Id".to_string(), text(id))]));
        // A reference to another graph names no entry.
        let graph = Byml::Dict(BTreeMap::from([("Id".to_string(), text("Sub")), ("Logic".to_string(), text("b.ain"))]));
        let group = Byml::Dict(BTreeMap::from([
            ("Logic".to_string(), text("Logic/a.ain")),
            ("References".to_string(), Byml::Array(vec![member(7, "Door"), graph, member(8, "")])),
        ]));
        assert_eq!(group_graphs(&group), ["Logic/a.ain"]);
        assert_eq!(graph_file("Logic/a.ain"), "Logic/a.ainb");
        assert_eq!(graph_file("Logic/Module/Set/Set_1.logic.module.ain"), "Logic/Set_1.logic.module.ainb");
        assert_eq!(group_members(&group), [(7, "Door"), (8, "")]);
        let area = Area::of(&Byml::Dict(BTreeMap::from([(GROUPS.to_string(), Byml::Array(vec![group]))])));
        assert_eq!(area.groups.len(), 1);
    }

    #[test]
    fn an_area_knows_its_entries_and_kinds() {
        let reference = (Some("Reference".to_string()), Some("Ride".to_string()));
        let own = (Some("NoticeLumbered".to_string()), Some("NoticeLumbered".to_string()));
        let doc = Byml::Dict(BTreeMap::from([(
            "Actors".to_string(),
            Byml::Array(vec![entry(1, "Obj_Tree", vec![record(1, 2, &own)]), entry(2, "Item_Fruit", vec![record(2, 1, &reference)])]),
        )]));
        let area = Area::of(&doc);
        assert_eq!(area.entries[&1].gyaml, "Obj_Tree");
        assert_eq!(area.entries[&2].links.iter().map(dst).collect::<Vec<_>>(), [Some(1)]);
        assert_eq!(area.kinds(), BTreeSet::from([reference.clone(), own.clone()]));
        assert_eq!((kind_label(&reference), kind_label(&own)), ("Ride (Reference)".to_string(), "NoticeLumbered".to_string()));
        let changed = with_kind(&with_dst(&record(1, 2, &own), 3), &(Some("Reference".into()), None));
        assert_eq!((dst(&changed), kind(&changed)), (Some(3), (Some("Reference".to_string()), None)));
        assert_eq!(changed.get("Src"), Some(&Byml::U64(1)));
    }
}
