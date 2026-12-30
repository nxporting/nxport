// The entries the editor added to map files in earlier sessions. The game reads them as its own, but no map section's static
// compound has their collision, so they need an actor with bodies of its own (PreActor::make_actor, make_own_bodies). An
// entry is one of them when a map file saved here has it and the game's own file of that name has not. (That a section has
// no shapes for an entry does not tell: the game has entries of its own without, the far ones.) Entries a saved section
// collision file has collision for are not among them.

use std::collections::HashSet;
use std::sync::OnceLock;

use crate::profile::engines::modulesystem::engine::banc::bcett;
use crate::profile::libs::byaml::byml::{self, Byml};
use crate::profile::libs::phive::static_compound_file::Bphsc;

static ADDED: OnceLock<HashSet<u64>> = OnceLock::new();

/// Whether the entry `hash` was added by the editor and saved.
pub fn contains(hash: u64) -> bool {
    ADDED.get_or_init(read).contains(&hash)
}

fn hashes(doc: &Byml) -> HashSet<u64> {
    let actors = doc.get("Actors").and_then(Byml::as_array).unwrap_or_default();
    actors.iter().filter_map(|a| a.get("Hash").and_then(Byml::as_u64)).collect()
}

fn read() -> HashSet<u64> {
    let mut added = HashSet::new();
    for (path, source) in crate::horizon::fs::mod_writer::sources_under("Banc") {
        let entries = byml::parse(&source).map(|d| hashes(&d));
        // A map the game does not have (a new one) is all added.
        let own = match bcett::shipped(crate::game::romfs(), &path) {
            Ok(Some(own)) => hashes(&own),
            Ok(None) => HashSet::new(),
            Err(e) => {
                println!("[!] Editor: {path}: {e}; what was added to it has no collision");
                continue;
            }
        };
        match entries {
            Ok(entries) => added.extend(entries.difference(&own)),
            Err(e) => println!("[!] Editor: the source of {path}: {e}"),
        }
    }
    // Entries the section's collision file has collision for (they were saved into it) need no bodies of their own.
    for (path, source) in crate::horizon::fs::mod_writer::sources_under("Phive/StaticCompoundBody") {
        match Bphsc::parse(&source).and_then(|f| f.entries()) {
            Ok(entries) => entries.iter().filter(|e| e.records() > 0).for_each(|e| {
                added.remove(&e.hash);
            }),
            Err(e) => println!("[!] Editor: the source of {path}: {e}"),
        }
    }
    if !added.is_empty() {
        println!("[+] Editor: {} saved additions make bodies of their own", added.len());
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn entries_by_hash() {
        let entry = |h: u64| Byml::Dict(BTreeMap::from([("Hash".to_string(), Byml::U64(h))]));
        let doc = Byml::Dict(BTreeMap::from([("Actors".to_string(), Byml::Array(vec![entry(1), entry(2)]))]));
        assert_eq!(hashes(&doc), HashSet::from([1, 2]));
        assert!(hashes(&Byml::Dict(BTreeMap::new())).is_empty());
    }
}
