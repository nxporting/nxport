// An actor type's pack: its parameter files, whose values they take from their $parent's where they have none of their own.

use std::sync::OnceLock;

use crate::editor::formats::byml::{self, Byml};
use crate::editor::formats::sarc::Sarc;
use crate::editor::formats::zstd_dict;

/// Reads a game file by its RomFS path.
pub type Files<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

pub struct ActorPack {
    name: String,
    sarc: Sarc,
}

/// The running game's files, a mod's in place of its own (host file reads: not on a render thread).
pub fn game_file(rel: &str) -> Option<Vec<u8>> {
    let path = crate::horizon::fs::resolve_to_file(&format!("content:/{rel}"))?;
    std::fs::read(path).ok()
}

/// A pack of the game's.
pub fn pack(path: &str, files: Files) -> Option<Sarc> {
    static DICTIONARY: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    let dictionary = DICTIONARY
        .get_or_init(|| zstd_dict::load_dictionaries(&files("Pack/ZsDic.pack.zs")?).ok()?.remove("pack.zsdic"))
        .as_ref()?;
    Sarc::parse(zstd_dict::decompress_with_dict(&files(path)?, dictionary).ok()?).ok()
}

/// A reference ("?Component/X.bgyml" or "Work/Component/X.gyml") as the path of the binary file in a pack.
pub fn file(reference: &str) -> String {
    let r = reference.trim_start_matches('?');
    let r = r.strip_prefix("Work/").unwrap_or(r);
    match r.strip_suffix(".gyml") {
        Some(stem) => format!("{stem}.bgyml"),
        None => r.to_string(),
    }
}

impl ActorPack {
    pub fn open(name: &str, files: Files) -> Option<ActorPack> {
        Some(ActorPack { name: name.to_string(), sarc: pack(&format!("Pack/Actor/{name}.pack.zs"), files)? })
    }

    pub fn doc(&self, path: &str) -> Option<Byml> {
        byml::parse(self.sarc.get(path)?).ok()
    }

    /// The path of the actor type's own parameters.
    pub fn actor(&self) -> String {
        format!("Actor/{}.engine__actor__ActorParam.bgyml", self.name)
    }

    /// The first value of `key` along the $parent chain of the file `start`.
    pub fn inherited(&self, start: String, key: &dyn Fn(&Byml) -> Option<Byml>) -> Option<Byml> {
        let mut path = start;
        for _ in 0..8 {
            let d = self.doc(&path)?;
            if let Some(v) = key(&d) {
                return Some(v);
            }
            let Some(Byml::String(parent)) = d.get("$parent") else { return None };
            path = file(parent);
        }
        None
    }
}
