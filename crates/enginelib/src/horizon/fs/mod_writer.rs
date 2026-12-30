// Writing a mod: files accumulated (ModBuilder) and saved as a mod folder the mod loader (mods.rs) reads, in the Switch
// mod layout (romfs/, exefs/). What is saved goes into the mod at the next start; while the game runs the loader shows it
// over the mod (Project::shown).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One output mod being built: paths relative to the mod root (e.g. "romfs/Foo/Bar.bin", "exefs/subsdk9") to their
/// bytes. Written as a mod folder in a loaded mod directory, so an edit becomes a standard, shippable mod.
#[derive(Clone, Default)]
pub struct ModBuilder {
    files: BTreeMap<String, Vec<u8>>,
    /// What files of the game's were made from, as edited (RomFS path without ".zs" to its bytes): kept with the mod, in
    /// its source folder, so it is edited again from them.
    sources: BTreeMap<String, Vec<u8>>,
    /// Paths (relative to the mod root) the saved mod no longer has: dropped from it at the next save.
    removed: BTreeSet<String>,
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
        let rel = rel.into();
        self.removed.remove(&rel);
        self.files.insert(rel, bytes);
    }

    /// Takes the file `rel` (relative to the mod root) out of the mod: it is dropped from the saved mod at the next save.
    pub fn remove(&mut self, rel: impl Into<String>) {
        let rel = rel.into();
        self.files.remove(&rel);
        self.removed.insert(rel);
    }

    /// Takes the source of the game's file `path` out of the mod.
    pub fn remove_source(&mut self, path: &str) {
        let name = source_name(path);
        self.sources.remove(&name);
        self.removed.insert(name);
    }

    /// The paths taken out of the mod.
    pub fn removed(&self) -> impl Iterator<Item = &str> {
        self.removed.iter().map(String::as_str)
    }

    pub fn clear(&mut self) {
        self.files.clear();
        self.sources.clear();
        self.removed.clear();
    }

    /// Drops what `saved` holds unchanged: what was set again after that copy was taken stays to be saved.
    pub fn remove_saved(&mut self, saved: &ModBuilder) {
        self.files.retain(|k, v| saved.files.get(k) != Some(v));
        self.sources.retain(|k, v| saved.sources.get(k) != Some(v));
        self.removed.retain(|k| !saved.removed.contains(k));
    }

    /// A file accumulated so far.
    pub fn get(&self, rel: &str) -> Option<&[u8]> {
        self.files.get(rel).map(Vec::as_slice)
    }

    /// Adds or replaces what the game's file `path` (RomFS-relative, without ".zs") is made from.
    pub fn set_source(&mut self, path: &str, bytes: Vec<u8>) {
        let name = source_name(path);
        self.removed.remove(&name);
        self.sources.insert(name, bytes);
    }

    pub fn source(&self, path: &str) -> Option<&[u8]> {
        self.sources.get(&source_name(path)).map(Vec::as_slice)
    }

    /// Whether it has a source for the game's file `path`, or takes it out of the mod.
    pub fn changes(&self, path: &str) -> bool {
        let name = source_name(path);
        self.sources.contains_key(&name) || self.removed.contains(&name)
    }

    /// Write the accumulated files into `dir`, keeping the others there. Returns `dir`.
    pub fn add_to(&self, dir: &Path) -> Result<PathBuf, String> {
        for (rel, bytes) in self.files.iter().chain(&self.sources) {
            let path = dir.join(rel);
            let parent = path.parent().ok_or_else(|| format!("invalid path '{rel}'"))?;
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(dir.to_path_buf())
    }
}

/// The mod tools write unless told otherwise.
pub const DEFAULT_MOD: &str = "nxport-editor";

/// The game being edited and the mod its changes go to. What is saved is kept beside the mod, in a folder of its own,
/// and becomes the mod at the next start: the running game's files do not change under it, and the mod as it was is kept.
#[derive(Clone)]
pub struct Project {
    pub romfs: PathBuf,
    /// The mod's folder; None if the game has no mod directory.
    pub dir: Option<PathBuf>,
}

/// Where the chosen mod's name is kept, for each game.
fn chosen_file() -> Option<PathBuf> {
    Some(crate::profile::data_dir()?.join("editor_mod.txt"))
}

/// The mod chosen to be edited the last time.
pub fn chosen() -> Option<String> {
    let name = std::fs::read_to_string(chosen_file()?).ok()?;
    Some(name.trim().to_string()).filter(|n| !n.is_empty())
}

/// Keeps the mod chosen to be edited for the next time.
pub fn choose(name: &str) -> Result<(), String> {
    let file = chosen_file().ok_or(NO_MODS)?;
    std::fs::write(&file, name).map_err(|e| format!("{}: {e}", file.display()))
}

/// The mods made here, by name: those with the files edits start from, or something saved for the next start.
pub fn made_here() -> Vec<String> {
    crate::horizon::fs::mod_roots().first().map(|r| made_in(r)).unwrap_or_default()
}

fn made_in(root: &Path) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for e in std::fs::read_dir(root).into_iter().flatten().flatten().filter(|e| e.path().is_dir()) {
        let name = e.file_name().to_string_lossy().into_owned();
        match name.strip_prefix('.') {
            Some(saved) if e.path().join("next").is_dir() => names.insert(saved.to_string()),
            None if e.path().join("source").is_dir() => names.insert(name),
            _ => false,
        };
    }
    names.into_iter().collect()
}

/// What the mod in `dir` makes the game's file `path` (RomFS-relative, without ".zs") from, if it was made here.
pub fn source_in(dir: &Path, path: &str) -> Option<Vec<u8>> {
    std::fs::read(dir.join(source_name(path))).ok()
}

impl Project {
    /// The running game's, with the mod named `name`: in the first directory mods are loaded from, so it is loaded the
    /// next time.
    pub fn current(name: &str) -> Project {
        let root = crate::horizon::fs::mod_roots().first();
        Project { romfs: crate::game::romfs().to_path_buf(), dir: root.map(|r| r.join(sanitize(name))) }
    }

    /// Where saves are kept: what the mod becomes at the next start, and what it was before the last.
    fn saves(&self) -> Option<PathBuf> {
        let dir = self.dir.as_ref()?;
        Some(dir.with_file_name(format!(".{}", dir.file_name()?.to_string_lossy())))
    }

    /// Where what is not saved is kept.
    pub fn unsaved(&self) -> Option<PathBuf> {
        self.saves()
    }

    fn next(&self) -> Option<PathBuf> {
        Some(self.saves()?.join("next"))
    }

    fn previous(&self) -> Option<PathBuf> {
        Some(self.saves()?.join("previous"))
    }

    /// What the running game is given of the saves, in place of the mods' and its own files: one folder for every mod saved
    /// to, as the game's files are looked up in the same places from its start to its end.
    pub fn shown(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.with_file_name(format!(".{DEFAULT_MOD}")).join("shown"))
    }

    /// What a file of the game's (RomFS path, ".zs" or not) was last made from: as staged, else as saved. None if this
    /// mod has not changed it.
    pub fn saved_source(&self, staged: &ModBuilder, path: &str) -> Option<Vec<u8>> {
        let path = game_path(path);
        if let Some(bytes) = staged.source(path) {
            return Some(bytes.to_vec());
        }
        let name = source_name(path);
        if staged.removed.contains(&name) {
            return None;
        }
        std::fs::read(self.newest()?.join(name)).ok()
    }

    /// Every file the mod has, saved or staged, as paths relative to the mod root (sources under "source/"), in order.
    pub fn mod_paths(&self, staged: &ModBuilder) -> Vec<String> {
        let mut found: BTreeSet<String> = staged.files.keys().chain(staged.sources.keys()).cloned().collect();
        if let Some(root) = self.newest() {
            let mut folders = vec![root.clone()];
            while let Some(at) = folders.pop() {
                for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
                    let path = e.path();
                    if path.is_dir() {
                        folders.push(path);
                    } else if let Ok(rel) = path.strip_prefix(&root) {
                        found.insert(rel.to_string_lossy().replace('\\', "/"));
                    }
                }
            }
        }
        found.retain(|p| !staged.removed.contains(p));
        found.into_iter().collect()
    }

    /// A file of the mod (path relative to the mod root), staged or else saved.
    pub fn mod_file(&self, staged: &ModBuilder, rel: &str) -> Option<Vec<u8>> {
        if staged.removed.contains(rel) {
            return None;
        }
        match staged.files.get(rel).or_else(|| staged.sources.get(rel)) {
            Some(bytes) => Some(bytes.clone()),
            None => std::fs::read(self.newest()?.join(rel)).ok(),
        }
    }

    /// The mod as last saved.
    fn newest(&self) -> Option<PathBuf> {
        self.next().filter(|n| n.is_dir()).or_else(|| self.dir.clone())
    }

    /// Saves the mod with `staged` in it, whole or not at all.
    pub fn save(&self, staged: &ModBuilder) -> Result<(), String> {
        let (from, next) = (self.newest().ok_or(NO_MODS)?, self.next().ok_or(NO_MODS)?);
        let building = next.with_file_name("building");
        remove_dir(&building)?;
        std::fs::create_dir_all(building.join("romfs")).map_err(|e| format!("{}: {e}", building.display()))?;
        copy_dir(&from, &building)?;
        for rel in &staged.removed {
            match std::fs::remove_file(building.join(rel)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{rel}: {e}")),
                _ => {}
            }
        }
        staged.add_to(&building)?;
        remove_dir(&next)?;
        rename(&building, &next)
    }

    /// Puts what was saved into the mod. At the start, before the mods are looked for.
    fn start(&self) -> Result<(), String> {
        let (Some(dir), Some(next), Some(previous)) = (&self.dir, self.next(), self.previous()) else { return Ok(()) };
        if !next.is_dir() {
            return Ok(());
        }
        if dir.is_dir() {
            remove_dir(&previous)?;
            rename(dir, &previous)?;
        }
        rename(&next, dir)
    }
}

const NO_MODS: &str = "no mod directory is configured for this game";

/// A game file's path as the game loads it: RomFS-relative, without ".zs".
pub fn game_path(path: &str) -> &str {
    let path = path.trim_start_matches('/');
    path.strip_suffix(".zs").unwrap_or(path)
}

/// Where in a mod the source of the game's file `path` is.
fn source_name(path: &str) -> String {
    format!("source/{}", game_path(path))
}

/// The sources of the map files (or whatever else is under the RomFS folder `folder`) in the mods made here: each file's
/// path as the game loads it, and what it was made from.
pub fn sources_under(folder: &str) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    for (_, dir) in crate::horizon::fs::mods() {
        let root = dir.join("source");
        let mut folders = vec![root.join(folder)];
        while let Some(at) = folders.pop() {
            for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
                let path = e.path();
                if path.is_dir() {
                    folders.push(path);
                } else if let (Ok(rel), Ok(bytes)) = (path.strip_prefix(&root), std::fs::read(&path)) {
                    found.push((rel.to_string_lossy().replace('\\', "/"), bytes));
                }
            }
        }
    }
    found
}

/// Puts what was saved into its mods under `root`, a directory mods are loaded from.
pub fn start(root: &Path) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(name) = name.strip_prefix('.').filter(|_| e.path().is_dir()) else { continue };
        let project = Project { romfs: PathBuf::new(), dir: Some(root.join(name)) };
        if let Some(shown) = project.shown() {
            let _ = remove_dir(&shown);
        }
        if !e.path().join("next").is_dir() {
            continue;
        }
        match project.start() {
            Ok(()) => println!("[+] Mods: the last save is in '{name}'"),
            Err(e) => println!("[!] Mods: the last save is not in '{name}': {e}"),
        }
    }
}

fn remove_dir(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", dir.display())),
        _ => Ok(()),
    }
}

fn rename(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::rename(from, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// Copies what is in `from`, if it exists, into `to`.
fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(from) else { return Ok(()) };
    for e in entries.flatten() {
        let (from, to) = (e.path(), to.join(e.file_name()));
        if from.is_dir() {
            std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
            copy_dir(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    Ok(())
}

/// A file-system-safe folder name.
pub fn sanitize(name: &str) -> String {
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

    /// What is saved is in the mod after the next start, not before.
    #[test]
    fn mods_made_here_are_found() {
        let root = std::env::temp_dir().join(format!("nxport-editor-made-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["Mine/source", "Someone's/romfs", ".New/next", ".Mine/previous"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        assert_eq!(made_in(&root), ["Mine", "New"]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn saves_are_in_the_mod_at_the_next_start() {
        let root = std::env::temp_dir().join(format!("nxport-editor-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = Project { romfs: root.join("game"), dir: Some(root.join("edits")) };
        let in_mod = |f: &str| std::fs::read(root.join("edits/romfs").join(f)).ok();
        let save = |f: &str, v: u8| {
            let mut b = ModBuilder::default();
            b.set(format!("romfs/{f}"), vec![v]);
            b.set_source(f, vec![v]);
            project.save(&b).unwrap();
        };

        save("a", 1);
        save("b", 2);
        assert_eq!((in_mod("a"), in_mod("b")), (None, None));
        assert_eq!(project.saved_source(&ModBuilder::default(), "a"), Some(vec![1]));
        start(&root);
        assert_eq!((in_mod("a"), in_mod("b")), (Some(vec![1]), Some(vec![2])));

        // The mod as it was is kept.
        save("a", 6);
        start(&root);
        assert_eq!((in_mod("a"), in_mod("b")), (Some(vec![6]), Some(vec![2])));
        assert_eq!(std::fs::read(root.join(".edits/previous/romfs/a")).ok(), Some(vec![1]));

        // A start cut short between its two steps is finished by the next.
        save("a", 7);
        std::fs::remove_dir_all(root.join(".edits/previous")).unwrap();
        std::fs::rename(root.join("edits"), root.join(".edits/previous")).unwrap();
        start(&root);
        assert_eq!(in_mod("a"), Some(vec![7]));
        assert_eq!(std::fs::read(root.join(".edits/previous/romfs/a")).ok(), Some(vec![6]));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_game_is_given_the_saves_of_any_mod() {
        let project = |name: &str| Project { romfs: PathBuf::new(), dir: Some(Path::new("mods").join(name)) };
        assert_eq!(project("another").shown(), project(DEFAULT_MOD).shown());
        assert_ne!(project("another").saves(), project(DEFAULT_MOD).saves());
    }

    #[test]
    fn folder_names_are_sanitized() {
        assert_eq!(sanitize("a/b:c"), "a_b_c");
        assert_eq!(sanitize("   "), "nxport-editor");
        assert_eq!(sanitize("My Mod-1.0"), "My Mod-1.0");
    }

    /// A file taken out is gone from the mod once saved, and from what is read before.
    #[test]
    fn removed_files_leave_the_mod() {
        let root = std::env::temp_dir().join(format!("nxport-editor-removed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let project = Project { romfs: root.join("game"), dir: Some(root.join("edits")) };
        let mut b = ModBuilder::default();
        b.set("romfs/a", vec![1]);
        b.set("romfs/b", vec![2]);
        b.set_source("a", vec![1]);
        project.save(&b).unwrap();

        let mut gone = ModBuilder::default();
        gone.remove("romfs/a");
        gone.remove_source("a");
        assert_eq!(project.saved_source(&gone, "a"), None);
        assert_eq!(project.mod_file(&gone, "romfs/a"), None);
        assert_eq!(project.mod_paths(&gone), vec!["romfs/b".to_string()]);
        project.save(&gone).unwrap();
        assert_eq!(project.mod_paths(&ModBuilder::default()), vec!["romfs/b".to_string()]);
        assert_eq!(project.saved_source(&ModBuilder::default(), "a"), None);

        // Set again after, the file stays.
        gone.set("romfs/a", vec![3]);
        assert_eq!(gone.removed().count(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn remove_saved_keeps_what_changed_since() {
        let mut live = ModBuilder::default();
        live.set("romfs/a", vec![1]);
        live.set("romfs/b", vec![2]);
        live.set_source("c", vec![3]);
        let taken = live.clone();
        live.set("romfs/b", vec![9]); // edited while saving
        live.set("romfs/d", vec![4]); // added while saving
        live.remove_saved(&taken);
        assert_eq!(live.get("romfs/a"), None);
        assert_eq!(live.get("romfs/b"), Some(&[9][..]));
        assert_eq!(live.get("romfs/d"), Some(&[4][..]));
        assert_eq!(live.source("c"), None);
    }
}
