// The editor's output: edits accumulated as a mod, written as a folder the mod loader (horizon::fs::mods) consumes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One output mod being built: paths relative to the mod root (e.g. "romfs/Foo/Bar.bin", "exefs/subsdk9") to their
/// bytes. Written as a mod folder in a loaded mod directory, so an edit becomes a standard, shippable mod.
#[derive(Default)]
pub struct ModBuilder {
    files: BTreeMap<String, Vec<u8>>,
}

impl ModBuilder {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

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

    /// The directory a named mod is written into: the first loaded mod root (horizon::fs::mod_roots), so the written
    /// mod is picked up on the next launch. None if the game has no mod directory configured.
    pub fn output_root() -> Option<PathBuf> {
        crate::horizon::fs::mod_roots().first().cloned()
    }

    /// Write the accumulated files into the mod named `name` (its other files are kept). Returns the folder.
    pub fn write(&self, name: &str) -> Result<PathBuf, String> {
        self.add_to(&Self::dir(name).ok_or("no mod directory is configured for this game")?)
    }

    /// A RomFS file as an edit of the mod `name` starts from it: as accumulated here, else as the mod has it, else the
    /// game's.
    pub fn base(&self, name: &str, rel: &str) -> Option<Vec<u8>> {
        let in_mod = format!("romfs/{}", rel.trim_start_matches('/'));
        self.get(&in_mod)
            .map(<[u8]>::to_vec)
            .or_else(|| std::fs::read(Self::dir(name)?.join(in_mod)).ok())
            .or_else(|| std::fs::read(crate::game::romfs().join(rel.trim_start_matches('/'))).ok())
    }

    /// A file accumulated so far.
    pub fn get(&self, rel: &str) -> Option<&[u8]> {
        self.files.get(rel).map(Vec::as_slice)
    }

    /// The folder a mod named `name` is written to.
    pub fn dir(name: &str) -> Option<PathBuf> {
        Some(Self::output_root()?.join(sanitize(name)))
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
