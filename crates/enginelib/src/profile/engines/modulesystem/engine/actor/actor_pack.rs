// An actor type's pack: its parameter files, whose values they take from their $parent's where they have none of their own.
// The game's registry of parameter files names each file and its parents; the text rules below serve what it keeps no file
// of: Phive's parameters, those a component reads for itself, and references that are no parameter file.

use crate::profile::engines::modulesystem::ares::param_registry::ParamFile;
use crate::profile::engines::modulesystem::ares::Handle;
use crate::profile::libs::byaml::byml::{self, Byml};

/// An actor type's pack, loaded (on the game's main thread).
pub struct ActorPack {
    name: String,
    pack: Handle,
}

/// A reference ("?Component/X.bgyml" or "Work/Component/X.gyml") as the path of the binary file in a pack, by its text.
pub(crate) fn file_by_text(reference: &str) -> String {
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

    /// A file the pack does not hold, as the resource system finds it in the packs it keeps loaded (Splatoon 3 keeps the
    /// shared parents, Work/Actor/ObjParent and the like, in its Bootup pack).
    pub fn resident_doc(path: &str) -> Option<Byml> {
        let handle = Handle::load(path)?;
        byml::parse(handle.data()).ok()
    }

    /// The file, in the pack or as the packs kept loaded have it.
    pub fn any_doc(&self, path: &str) -> Option<Byml> {
        self.doc(path).or_else(|| Self::resident_doc(path))
    }

    /// The path of the actor type's own parameters.
    pub fn actor(&self) -> String {
        format!("Actor/{}.engine__actor__ActorParam.bgyml", self.name)
    }

    /// The paths of the file `reference` names and of the files it takes values from ($parent), nearest first: the game's
    /// resolution where its registry has the file, else the references' text.
    pub fn chain(&self, reference: &str) -> Vec<String> {
        let by_game = ParamFile::open(reference).map(|f| f.chain()).unwrap_or_default();
        if !by_game.is_empty() {
            return by_game;
        }
        self.chain_by_text(reference)
    }

    /// The same by the references' text.
    pub fn chain_by_text(&self, reference: &str) -> Vec<String> {
        let (mut path, mut seen) = (file_by_text(reference), Vec::new());
        // A chain that comes back to a file it read ends there.
        while !seen.contains(&path) {
            seen.push(path.clone());
            let Some(Byml::String(parent)) = self.any_doc(&path).and_then(|d| d.get("$parent").cloned()) else { break };
            path = file_by_text(&parent);
        }
        seen
    }

    /// The path in the pack of the file `reference` names.
    pub fn path(&self, reference: &str) -> String {
        self.chain(reference).into_iter().next().unwrap_or_else(|| file_by_text(reference))
    }

    /// The first value of `key` along the chain of the file `reference` names.
    pub fn inherited(&self, reference: &str, key: &dyn Fn(&Byml) -> Option<Byml>) -> Option<Byml> {
        self.chain(reference).iter().find_map(|path| self.any_doc(path).and_then(|d| key(&d)))
    }
}
