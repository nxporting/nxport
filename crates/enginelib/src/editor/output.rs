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

    /// Write the accumulated files as a mod named `name` in the output root (`<output_root>/<name>/<rel...>`),
    /// replacing any folder of that name. Returns the folder written.
    pub fn write(&self, name: &str) -> Result<PathBuf, String> {
        let root = Self::output_root().ok_or("no mod directory is configured for this game")?;
        self.write_to(&root.join(sanitize(name)))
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

    /// Write the accumulated files into `dir` (its contents replaced), each at its relative path. Returns `dir`.
    pub fn write_to(&self, dir: &Path) -> Result<PathBuf, String> {
        let _ = std::fs::remove_dir_all(dir);
        self.add_to(dir)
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

    /// Staged files land at their relative paths under the output folder, nested dirs created.
    #[test]
    fn writes_the_staged_tree() {
        let mut b = ModBuilder::default();
        b.set("romfs/Pack/Actor/Foo.bin", vec![1, 2, 3]);
        b.set("exefs/subsdk9", vec![9]);
        assert_eq!(b.len(), 2);
        let dir = std::env::temp_dir().join(format!("nxport-editor-out-{}", std::process::id()));
        let out = b.write_to(&dir).expect("write");
        assert_eq!(out, dir);
        assert_eq!(std::fs::read(dir.join("romfs/Pack/Actor/Foo.bin")).unwrap(), vec![1, 2, 3]);
        assert_eq!(std::fs::read(dir.join("exefs/subsdk9")).unwrap(), vec![9]);
        // Writing again replaces the folder (a removed file does not linger).
        let mut b2 = ModBuilder::default();
        b2.set("romfs/Only.bin", vec![7]);
        b2.write_to(&dir).expect("rewrite");
        assert!(!dir.join("exefs/subsdk9").exists());
        assert_eq!(std::fs::read(dir.join("romfs/Only.bin")).unwrap(), vec![7]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn folder_names_are_sanitized() {
        assert_eq!(sanitize("a/b:c"), "a_b_c");
        assert_eq!(sanitize("   "), "nxport-editor");
        assert_eq!(sanitize("My Mod-1.0"), "My Mod-1.0");
    }
}
