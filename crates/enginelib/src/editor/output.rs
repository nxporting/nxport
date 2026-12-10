// The editor's output: edits accumulated as a mod, written as a folder the mod loader (horizon::fs::mods) consumes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One output mod being built: paths relative to the mod root (e.g. "romfs/Foo/Bar.bin", "exefs/subsdk9") to their
/// bytes. Written as a mod folder in a loaded mod directory, so an edit becomes a standard, shippable mod.
#[derive(Clone, Default)]
pub struct ModBuilder {
    files: BTreeMap<String, Vec<u8>>,
}

impl ModBuilder {
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// Add or replace a file (`rel` is relative to the mod root, e.g. "romfs/...").
    pub fn set(&mut self, rel: impl Into<String>, bytes: Vec<u8>) {
        self.files.insert(rel.into(), bytes);
    }

    pub fn clear(&mut self) {
        self.files.clear();
    }

    /// A file accumulated so far.
    pub fn get(&self, rel: &str) -> Option<&[u8]> {
        self.files.get(rel).map(Vec::as_slice)
    }

    /// Write the accumulated files into `dir`, keeping the others there. Returns `dir`.
    pub fn add_to(&self, dir: &Path) -> Result<PathBuf, String> {
        for (rel, bytes) in &self.files {
            let path = dir.join(rel);
            let parent = path.parent().ok_or_else(|| format!("invalid path '{rel}'"))?;
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(dir.to_path_buf())
    }
}

/// The game being edited and the mod its changes go to.
#[derive(Clone)]
pub struct Project {
    pub romfs: PathBuf,
    /// The mod's folder; None if the game has no mod directory.
    pub dir: Option<PathBuf>,
}

impl Project {
    /// The running game's, with the mod named `name`: in the first directory mods are loaded from, so it is loaded the
    /// next time.
    pub fn current(name: &str) -> Project {
        let root = crate::horizon::fs::mod_roots().first();
        Project { romfs: crate::game::romfs().to_path_buf(), dir: root.map(|r| r.join(sanitize(name))) }
    }

    /// One of the game's RomFS files.
    pub fn original(&self, rel: &str) -> Option<Vec<u8>> {
        std::fs::read(self.romfs.join(rel.trim_start_matches('/'))).ok()
    }

    /// A RomFS file as an edit starts from it: as in `staged`, else as the mod has it, else the game's.
    pub fn base(&self, staged: &ModBuilder, rel: &str) -> Option<Vec<u8>> {
        let in_mod = format!("romfs/{}", rel.trim_start_matches('/'));
        staged
            .get(&in_mod)
            .map(<[u8]>::to_vec)
            .or_else(|| std::fs::read(self.dir.as_ref()?.join(in_mod)).ok())
            .or_else(|| self.original(rel))
    }

    /// The game's resource size table (its name has the game's version), as a RomFS path.
    pub fn size_table(&self) -> Option<String> {
        std::fs::read_dir(self.romfs.join("System/Resource"))
            .ok()?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .find(|name| name.ends_with(".rsizetable.zs"))
            .map(|name| format!("System/Resource/{name}"))
    }

    /// Writes `staged` into the mod. Returns its folder.
    pub fn write(&self, staged: &ModBuilder) -> Result<PathBuf, String> {
        staged.add_to(self.dir.as_ref().ok_or("no mod directory is configured for this game")?)
    }
}

/// A file-system-safe folder name.
fn sanitize(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || "-_ .".contains(c) { c } else { '_' })
        .collect();
    let n = n.trim();
    if n.is_empty() {
        "nxport-editor".to_string()
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Staged files land at their relative paths under the output folder, nested dirs created; others there stay.
    #[test]
    fn writes_the_staged_tree() {
        let mut b = ModBuilder::default();
        b.set("romfs/Pack/Actor/Foo.bin", vec![1, 2, 3]);
        b.set("exefs/subsdk9", vec![9]);
        assert_eq!(b.len(), 2);
        let dir = std::env::temp_dir().join(format!("nxport-editor-out-{}", std::process::id()));
        assert_eq!(b.add_to(&dir).expect("write"), dir);
        let mut b2 = ModBuilder::default();
        b2.set("exefs/subsdk9", vec![7]);
        b2.add_to(&dir).expect("write again");
        assert_eq!(std::fs::read(dir.join("romfs/Pack/Actor/Foo.bin")).unwrap(), vec![1, 2, 3]);
        assert_eq!(std::fs::read(dir.join("exefs/subsdk9")).unwrap(), vec![7]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn folder_names_are_sanitized() {
        assert_eq!(sanitize("a/b:c"), "a_b_c");
        assert_eq!(sanitize("   "), "nxport-editor");
        assert_eq!(sanitize("My Mod-1.0"), "My Mod-1.0");
    }
}
