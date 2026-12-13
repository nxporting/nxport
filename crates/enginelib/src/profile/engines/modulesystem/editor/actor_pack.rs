// An actor type's pack: its parameter files, whose values they take from their $parent's where they have none of their own.

use crate::profile::engines::modulesystem::ares::Handle;
use crate::profile::engines::modulesystem::editor::byml::{self, Byml};

/// An actor type's pack, loaded (on the game's main thread).
pub struct ActorPack {
    name: String,
    pack: Handle,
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
    pub fn open(name: &str) -> Option<ActorPack> {
        let pack = Handle::load(&format!("Pack/Actor/{name}.pack"))?;
        pack.archive()?;
        Some(ActorPack { name: name.to_string(), pack })
    }

    pub fn doc(&self, path: &str) -> Option<Byml> {
        byml::parse(self.pack.archive()?.get_file(path)?).ok()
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
