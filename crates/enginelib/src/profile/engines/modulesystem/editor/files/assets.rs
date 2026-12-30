// The game's files as the editor lists them: any RomFS folder, read when it is opened, with the mods over it, each file
// with its kind (by its name's extension) and whether the project (a mod) provides it.

/// What a file is, by its name (a `.zs` file is the same kind as its name without it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Folder,
    /// A map's placement (Banc, `.bcett.byml`).
    Map,
    /// Another BYML document (`.byml`, `.bgyml`: parameters, tables).
    Byml,
    /// An archive of other files (`.pack`, `.sarc`, `.blarc`, `.bfarc`).
    Archive,
    /// Models (`.bfres`), textures (`.bntx`).
    Model,
    Texture,
    /// AI and logic graphs (`.ainb`), event flows (`.bfevfl`).
    Logic,
    Event,
    /// Text (`.msbt`, `.msbp`).
    Text,
    /// Effects (`.esetb`, `.ptcl`), UI layouts and their animations (`.bflyt`, `.bflan`).
    Effect,
    Layout,
    /// Physics shapes and settings (`.bphsh`, `.bphsc`, `.bphcl`, `.bphnm`).
    Physics,
    /// Sound (`.bars`, `.bfwav`, `.bfstm`, `.bwav`).
    Sound,
    /// agl parameter files (AAMP): env sets and their parts (`.baglenvset`, `.baglenv`, `.bglght`, `.bgsdw`, `.bgenv`,
    /// any `.bagl*`), `.bgparamlist`.
    Parameters,
    Other,
}

impl Kind {
    /// The kind of a file of this name.
    pub fn of(name: &str) -> Kind {
        let name = name.strip_suffix(".zs").unwrap_or(name).to_ascii_lowercase();
        if name.ends_with(".bcett.byml") {
            return Kind::Map;
        }
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        match ext {
            "byml" | "bgyml" | "byaml" => Kind::Byml,
            "pack" | "sarc" | "blarc" | "bfarc" | "szs" | "genvb" => Kind::Archive,
            "bfres" => Kind::Model,
            "bntx" | "txtg" => Kind::Texture,
            "ainb" => Kind::Logic,
            "bfevfl" | "bfevtm" => Kind::Event,
            "msbt" | "msbp" => Kind::Text,
            "esetb" | "ptcl" => Kind::Effect,
            "bflyt" | "bflan" | "bflim" => Kind::Layout,
            "bphsh" | "bphsc" | "bphcl" | "bphnm" | "bphyd" => Kind::Physics,
            "bars" | "bfwav" | "bfstm" | "bwav" | "bfsar" => Kind::Sound,
            "bgparamlist" | "aamp" | "bglght" | "bgsdw" | "bgenv" => Kind::Parameters,
            e if e.starts_with("bagl") => Kind::Parameters,
            _ => Kind::Other,
        }
    }

    /// A short word for the list.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Folder => "folder",
            Kind::Map => "map",
            Kind::Byml => "data",
            Kind::Archive => "archive",
            Kind::Model => "model",
            Kind::Texture => "texture",
            Kind::Logic => "logic",
            Kind::Event => "event",
            Kind::Text => "text",
            Kind::Effect => "effect",
            Kind::Layout => "layout",
            Kind::Physics => "physics",
            Kind::Sound => "sound",
            Kind::Parameters => "parameters",
            Kind::Other => "file",
        }
    }
}

/// One entry of a folder.
#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub kind: Kind,
    /// Bytes (0 for a folder, or if unknown).
    pub size: u64,
    /// The project (a mod) provides it, over or beside the game's.
    pub changed: bool,
    /// The packs that hold a file of this path (0: loose only), and whether it is also a loose file.
    pub packs: u32,
    pub loose: bool,
}

/// A RomFS folder's entries (`rel` relative to the RomFS root, "" for the root), folders first, then by name; empty if
/// the folder is nowhere.
pub fn folder(rel: &str) -> Vec<Asset> {
    let Some(listed) = crate::horizon::fs::romfs::listing(rel) else { return Vec::new() };
    // A mod's folder on a Mac has hidden files of the system's own.
    sorted(listed.into_iter().filter(|e| !e.name.starts_with('.')).map(|e| {
        let (dir, size) = e.kind.unwrap_or((false, 0));
        Asset {
            kind: if dir { Kind::Folder } else { Kind::of(&e.name) },
            size: if dir { 0 } else { size },
            name: e.name,
            changed: e.of_mod,
            packs: 0,
            loose: !dir,
        }
    }))
}

/// A folder as the game's loads see it (`rel` "" for the root): its RomFS entries by the paths the game loads them by (no
/// ".zs", which the resource system adds itself), and the files packs hold there (`packed`: every pack file's path and the
/// number of packs holding it, in path order), folders first, then by name.
pub fn loaded_folder<'a>(rel: &str, packed: impl Iterator<Item = (&'a str, u32)>) -> Vec<Asset> {
    let mut by_name: std::collections::BTreeMap<String, Asset> = std::collections::BTreeMap::new();
    for mut a in folder(rel) {
        if a.kind != Kind::Folder {
            if let Some(stem) = a.name.strip_suffix(".zs") {
                a.name = stem.to_string();
            }
        }
        by_name.insert(a.name.clone(), a);
    }
    merge_packed(rel, packed, &mut by_name);
    sorted(by_name.into_values())
}

fn merge_packed<'a>(rel: &str, packed: impl Iterator<Item = (&'a str, u32)>, by_name: &mut std::collections::BTreeMap<String, Asset>) {
    let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
    for (path, packs) in packed {
        let Some(rest) = path.strip_prefix(&prefix) else { continue };
        let (name, folder) = match rest.split_once('/') {
            Some((dir, _)) => (dir, true),
            None => (rest, false),
        };
        let entry = by_name.entry(name.to_string()).or_insert_with(|| Asset {
            name: name.to_string(),
            kind: if folder { Kind::Folder } else { Kind::of(name) },
            size: 0,
            changed: false,
            packs: 0,
            loose: false,
        });
        if !folder {
            entry.packs = packs;
        }
    }
}

fn sorted(entries: impl Iterator<Item = Asset>) -> Vec<Asset> {
    let mut v: Vec<Asset> = entries.collect();
    v.sort_by(|a, b| (a.kind != Kind::Folder).cmp(&(b.kind != Kind::Folder)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_name() {
        assert_eq!(Kind::of("Plaza_Day.bcett.byml.zs"), Kind::Map);
        assert_eq!(Kind::of("Fld_Plaza.bgyml"), Kind::Byml);
        assert_eq!(Kind::of("Scene.pack.zs"), Kind::Archive);
        assert_eq!(Kind::of("Npc_Test.bfres.zs"), Kind::Model);
        assert_eq!(Kind::of("Player.ainb"), Kind::Logic);
        assert_eq!(Kind::of("README"), Kind::Other);
        assert_eq!(Kind::of("Default.Nin_NX_NVN.genvb.zs"), Kind::Archive);
        assert_eq!(Kind::of("day/defaultday.baglenv"), Kind::Parameters);
        assert_eq!(Kind::of("night/defaultnight.bglght"), Kind::Parameters);
    }

    #[test]
    fn pack_files_join_the_folder_they_load_from() {
        let mut by_name = std::collections::BTreeMap::new();
        let loose = Asset { name: "A.bgyml".into(), kind: Kind::Byml, size: 3, changed: false, packs: 0, loose: true };
        by_name.insert(loose.name.clone(), loose);
        let packed = [("Actor/A.bgyml", 2), ("Actor/B.bgyml", 1), ("Actor/Sub/C.bgyml", 1), ("Other/D.bgyml", 1)];
        merge_packed("Actor", packed.into_iter(), &mut by_name);
        let v = sorted(by_name.into_values());
        let names: Vec<(&str, u32, bool)> = v.iter().map(|a| (a.name.as_str(), a.packs, a.loose)).collect();
        assert_eq!(names, [("Sub", 0, false), ("A.bgyml", 2, true), ("B.bgyml", 1, false)]);
    }

    #[test]
    fn folders_first_then_names() {
        let a = |name: &str, kind| Asset { name: name.into(), kind, size: 0, changed: false, packs: 0, loose: true };
        let v = sorted([a("b.byml", Kind::Byml), a("Zeta", Kind::Folder), a("a.byml", Kind::Byml), a("alpha", Kind::Folder)].into_iter());
        let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["alpha", "Zeta", "a.byml", "b.byml"]);
    }
}
