// What was changed and not saved, kept in a file as it is changed: should the game end before it is saved, it can be taken
// in again the next time.

use std::path::{Path, PathBuf};

use crate::profile::engines::modulesystem::editor::document::Document;
use crate::profile::libs::byaml::byml::{self, Byml};
use crate::horizon::fs::mod_writer::Project;

/// What is kept now, and what was left when the game last ended.
const NOW: &str = "unsaved.byml";
const LEFT: &str = "unsaved_left.byml";

#[derive(Default)]
pub struct Journal {
    /// Where it is kept; None until it is first looked for.
    dir: Option<PathBuf>,
    /// What was left, until it is taken in or thrown away.
    left: Vec<Byml>,
}

impl Journal {
    /// Keeps what `document` has unsaved. Each frame.
    pub fn update(&mut self, document: &mut Document, project: &Project) -> Result<(), String> {
        let Some(dir) = project.unsaved() else { return Ok(()) };
        if self.dir.as_ref() != Some(&dir) {
            self.left = find_left(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            self.dir = Some(dir.clone());
        }
        if !document.take_touched() {
            return Ok(());
        }
        let file = dir.join(NOW);
        match document.pack() {
            Byml::Array(a) if a.is_empty() => remove(&file),
            packed => write(&file, &packed),
        }
        .map_err(|e| format!("{}: {e}", file.display()))
    }

    /// How many changes were left.
    pub fn left(&self) -> usize {
        self.left.len()
    }

    /// Takes in what was left. Returns how many changes that were.
    pub fn restore(&mut self, document: &mut Document, project: &Project) -> Result<usize, String> {
        let count = document.unpack(&Byml::Array(std::mem::take(&mut self.left)), project);
        self.update(document, project)?;
        // Only now: it is in the other file.
        self.remove_left()?;
        Ok(count)
    }

    /// Throws away what was left.
    pub fn discard(&mut self) -> Result<(), String> {
        self.left.clear();
        self.remove_left()
    }

    fn remove_left(&self) -> Result<(), String> {
        let Some(file) = self.dir.as_ref().map(|d| d.join(LEFT)) else { return Ok(()) };
        remove(&file).map_err(|e| format!("{}: {e}", file.display()))
    }
}

/// What was left in `dir`, which is then in the one file of it alone.
fn find_left(dir: &Path) -> std::io::Result<Vec<Byml>> {
    let mut left: Vec<Byml> = Vec::new();
    for name in [NOW, LEFT] {
        // The later of two changes of the same entry.
        for item in read(&dir.join(name)) {
            if !left.iter().any(|l| l.get("Hash") == item.get("Hash")) {
                left.push(item);
            }
        }
    }
    if !left.is_empty() {
        write(&dir.join(LEFT), &Byml::Array(left.clone()))?;
        remove(&dir.join(NOW))?;
    }
    Ok(left)
}

fn read(file: &Path) -> Vec<Byml> {
    let Ok(data) = std::fs::read(file) else { return Vec::new() };
    match byml::parse(&data) {
        Ok(Byml::Array(a)) => a,
        _ => {
            println!("[!] Editor: {} is not what it should be", file.display());
            Vec::new()
        }
    }
}

/// Whole or not at all.
fn write(file: &Path, what: &Byml) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = file.with_extension("new");
    std::fs::write(&new, byml::write(what))?;
    std::fs::rename(new, file)
}

fn remove(file: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(hash: u64, n: i32) -> Byml {
        Byml::Dict([("Hash".to_string(), Byml::U64(hash)), ("N".to_string(), Byml::I32(n))].into())
    }

    #[test]
    fn what_was_left_twice_is_kept_whole() {
        let dir = std::env::temp_dir().join(format!("nxport_journal_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(find_left(&dir).unwrap().is_empty());
        write(&dir.join(LEFT), &Byml::Array(vec![change(1, 1), change(2, 1)])).unwrap();
        write(&dir.join(NOW), &Byml::Array(vec![change(2, 2), change(3, 2)])).unwrap();
        let expected = vec![change(2, 2), change(3, 2), change(1, 1)];
        assert_eq!(find_left(&dir).unwrap(), expected);
        assert!(!dir.join(NOW).exists());
        assert_eq!(find_left(&dir).unwrap(), expected, "and the time after");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
