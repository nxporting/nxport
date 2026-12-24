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
            "bntx" => Kind::Texture,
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
}

/// A RomFS folder's entries (`rel` relative to the RomFS root, "" for the root), folders first, then by name; empty if
/// the folder is nowhere.
pub fn folder(rel: &str) -> Vec<Asset> {
    let Some(listed) = crate::horizon::fs::romfs::listing(rel) else { return Vec::new() };
    sorted(listed.into_iter().map(|e| {
        let (dir, size) = e.kind.unwrap_or((false, 0));
        Asset { kind: if dir { Kind::Folder } else { Kind::of(&e.name) }, size: if dir { 0 } else { size }, name: e.name, changed: e.of_mod }
    }))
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
    fn folders_first_then_names() {
        let a = |name: &str, kind| Asset { name: name.into(), kind, size: 0, changed: false };
        let v = sorted([a("b.byml", Kind::Byml), a("Zeta", Kind::Folder), a("a.byml", Kind::Byml), a("alpha", Kind::Folder)].into_iter());
        let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["alpha", "Zeta", "a.byml", "b.byml"]);
    }
}
