// A map entry's links: the records of its Links field, each naming another entry of the same map file (Dst) from the
// entry itself (Src), by the link's name (Name) and the class of its record (Gyaml: Reference for a link known by its
// name alone, else a class of its own, which the link is named after). The map file's entries are what links can name.
// An entry's references to rails (rails.rs) are records of the same shape, kinds alike.

use std::collections::{BTreeMap, BTreeSet};

use super::byml::Byml;

/// The field of a map entry that holds its links.
pub const FIELD: &str = "Links";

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
}

impl Area {
    pub fn of(doc: &Byml) -> Area {
        let actors = doc.get("Actors").and_then(Byml::as_array).unwrap_or_default();
        let entries = actors
            .iter()
            .filter_map(|a| {
                let hash = a.get("Hash").and_then(super::ui::byml_u64)?;
                let entry = Entry {
                    gyaml: a.get("Gyaml").and_then(Byml::as_str).unwrap_or_default().to_string(),
                    name: a.get("Name").and_then(Byml::as_str).map(str::to_string),
                    links: a.get(FIELD).and_then(Byml::as_array).unwrap_or_default().to_vec(),
                    rails: a.get(super::rails::FIELD).and_then(Byml::as_array).unwrap_or_default().to_vec(),
                };
                Some((hash, entry))
            })
            .collect();
        let rails = doc.get(super::rails::FIELD).and_then(Byml::as_array).unwrap_or_default().to_vec();
        Area { entries, rails }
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

/// The entry a link names.
pub fn dst(link: &Byml) -> Option<u64> {
    link.get("Dst").and_then(super::ui::byml_u64)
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
