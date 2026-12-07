// The editor's output: edits accumulated as a mod, written as a folder the mod loader (horizon::fs::mods) consumes.

use std::collections::BTreeMap;
use std::path::PathBuf;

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

    /// Write the accumulated files as `<output_root>/<name>/<rel...>`, replacing any folder of that name. Returns the
    /// folder written.
    pub fn write(&self, name: &str) -> Result<PathBuf, String> {
        let root = Self::output_root().ok_or("no mod directory is configured for this game")?;
        let dir = root.join(sanitize(name));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, bytes) in &self.files {
            let path = dir.join(rel);
            let parent = path.parent().ok_or_else(|| format!("invalid path '{rel}'"))?;
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(dir)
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
