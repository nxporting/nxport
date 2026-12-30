// What would not work in the mod being edited: references in its map files to entries and rails that are not there, entries
// with the same hash, and files another loaded mod has too. What the game's own files have that way is no problem.

use std::collections::{BTreeMap, BTreeSet};

use crate::profile::libs::byaml::byml::Byml;
use crate::profile::engines::modulesystem::editor::changes::mod_changes::{actors, gyaml, other_half, rails_of};
use crate::profile::engines::modulesystem::engine::banc::links;
use crate::profile::engines::modulesystem::engine::banc::rails;

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    /// The map file and the entry in it to go to, where it is about one.
    pub entry: Option<(String, u64)>,
    pub text: String,
}

/// The problems of the mod's map files `docs` (each as shipped, if it is, and as the mod has it); `game` gives a map file the mod
/// has not.
pub fn of_maps(docs: &BTreeMap<String, (Option<Byml>, Byml)>, game: &dyn Fn(&str) -> Option<Byml>) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (file, (shipped, mine)) in docs {
        // The other file of its area, as shipped and as the game will have it.
        let (other_shipped, other_mine) = match other_half(file).map(|o| (docs.get(&o), o)) {
            Some((Some((shipped, mine)), _)) => (shipped.clone(), Some(mine.clone())),
            Some((None, o)) => {
                let doc = game(&o);
                (doc.clone(), doc)
            }
            None => (None, None),
        };
        let hashes = |docs: [Option<&Byml>; 2]| -> BTreeSet<u64> { docs.into_iter().flatten().flat_map(actors).map(|(h, _)| h).collect() };
        let there = hashes([Some(mine), other_mine.as_ref()]);
        let was_there = hashes([shipped.as_ref(), other_shipped.as_ref()]);
        let rails_there: BTreeSet<u64> = rails_of(mine).into_iter().map(|(h, _)| h).collect();
        let rails_were: BTreeSet<u64> = shipped.iter().flat_map(rails_of).map(|(h, _)| h).collect();
        let before: BTreeMap<u64, &Byml> = shipped.iter().flat_map(actors).collect();

        let mut seen = BTreeSet::new();
        for (hash, entry) in actors(mine) {
            let mut add = |text: String| problems.push(Problem { entry: Some((file.clone(), hash)), text: format!("{}: {text}", gyaml(entry)) });
            if !seen.insert(hash) {
                add(format!("another entry of its map file has its hash ({hash:#018x})"));
            }
            for (field, there, were, what) in [(links::FIELD, &there, &was_there, "an entry"), (rails::FIELD, &rails_there, &rails_were, "a rail")] {
                let named = |e: &Byml| -> Vec<(u64, String)> {
                    let list = e.get(field).and_then(Byml::as_array).unwrap_or_default();
                    list.iter().filter_map(|l| Some((links::dst(l)?, links::kind_label(&links::kind(l))))).collect()
                };
                let had: BTreeSet<u64> = before.get(&hash).map(|e| named(e).into_iter().map(|(d, _)| d).collect()).unwrap_or_default();
                for (dst, kind) in named(entry) {
                    // The game's own reference to something it does not have there either stays as it is.
                    if !there.contains(&dst) && (were.contains(&dst) || !had.contains(&dst)) {
                        add(format!("{kind} names {what} that is not there ({dst:#018x})"));
                    }
                }
            }
        }
    }
    problems
}

/// The other mods that have some of the files `paths` (relative to a mod's folder) too: the game gets one mod's copy of each.
pub fn of_other_mods(paths: &[String], others: &[(String, std::path::PathBuf)]) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (name, dir) in others {
        let same: Vec<&str> = paths.iter().filter(|p| p.starts_with("romfs/") || p.starts_with("exefs/")).filter(|p| dir.join(p).is_file()).map(String::as_str).collect();
        if let Some(first) = same.first() {
            let more = if same.len() > 1 { format!(" and {} more", same.len() - 1) } else { String::new() };
            problems.push(Problem { entry: None, text: format!("The mod {name} changes the same files, and the game gets only one mod's: {first}{more}") });
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "Banc/A_Static.bcett.byml";

    fn dict(fields: &[(&str, Byml)]) -> Byml {
        Byml::Dict(fields.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    }

    fn entry(hash: u64, to: &[u64]) -> Byml {
        let list = to.iter().map(|&d| links::record(hash, d, &(Some("Reference".to_string()), Some("Reference".to_string())))).collect();
        dict(&[("Hash", Byml::U64(hash)), ("Gyaml", Byml::String("Tree".into())), (links::FIELD, Byml::Array(list))])
    }

    fn map(entries: Vec<Byml>) -> Byml {
        dict(&[("Actors", Byml::Array(entries))])
    }

    fn found(shipped: Byml, mine: Byml, other: Option<Byml>) -> usize {
        of_maps(&BTreeMap::from([(FILE.to_string(), (Some(shipped), mine))]), &|_| other.clone()).len()
    }

    #[test]
    fn a_link_to_an_entry_taken_out_is_a_problem() {
        let shipped = map(vec![entry(1, &[2]), entry(2, &[])]);
        assert_eq!(found(shipped.clone(), shipped.clone(), None), 0);
        assert_eq!(found(shipped.clone(), map(vec![entry(1, &[2])]), None), 1);
        // A new link to nothing, and one into the area's other file.
        assert_eq!(found(shipped.clone(), map(vec![entry(1, &[2, 7]), entry(2, &[])]), None), 1);
        assert_eq!(found(shipped, map(vec![entry(1, &[2, 7]), entry(2, &[])]), Some(map(vec![entry(7, &[])]))), 0);
    }

    #[test]
    fn the_games_own_dangling_link_is_none() {
        let shipped = map(vec![entry(1, &[9])]);
        assert_eq!(found(shipped.clone(), shipped, None), 0);
    }

    #[test]
    fn a_hash_used_twice_is_a_problem() {
        assert_eq!(found(map(vec![entry(1, &[])]), map(vec![entry(1, &[]), entry(1, &[])]), None), 1);
    }
}
