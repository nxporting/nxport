// Where a game's saves, mods and caches are kept.

use super::for_title;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The running game's data directory: games/<title id> in nxport's application data (config::support_dir), holding its
/// saves (save/), mods (mods/), shader cache (shader_cache/), the stages that cache lacks (shader_dump_missing/) and
/// translated_shaders/. The first time, a directory of the older layout (named after the game's title) is moved into it.
pub fn data_dir() -> Option<&'static Path> {
    static D: OnceLock<Option<PathBuf>> = OnceLock::new();
    D.get_or_init(|| {
        let tid = crate::game::title_id()?;
        let nxport = crate::config::support_dir()?;
        let support = nxport.parent()?;
        let dir = nxport.join("games").join(format!("{tid:016x}"));
        if let Some(p) = for_title(tid) {
            move_old_data(&support.join(p.name.replace(':', " -")), &dir);
        }
        Some(dir)
    })
    .as_deref()
}

/// A directory in the running game's data directory.
pub fn data_subdir(name: &str) -> Option<PathBuf> {
    Some(data_dir()?.join(name))
}

/// Moves the entries of `old` into `new`, leaving any whose name `new` already has; removes `old` once empty.
fn move_old_data(old: &Path, new: &Path) {
    let Ok(entries) = std::fs::read_dir(old) else { return };
    if let Err(e) = std::fs::create_dir_all(new) {
        eprintln!("[!] data: {}: {e}", new.display());
        return;
    }
    for e in entries.flatten() {
        let to = new.join(e.file_name());
        if to.exists() {
            eprintln!("[!] data: {} left in place: {} exists", e.path().display(), to.display());
        } else if let Err(err) = std::fs::rename(e.path(), &to) {
            eprintln!("[!] data: moving {} to {}: {err}", e.path().display(), to.display());
        } else {
            println!("[+] data: moved {} to {}", e.path().display(), to.display());
        }
    }
    let _ = std::fs::remove_dir(old);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_data_moves_without_replacing_anything() {
        let root = std::env::temp_dir().join(format!("nxport-move-test-{}", std::process::id()));
        let (old, new) = (root.join("Old Title"), root.join("games/0100000000000000"));
        std::fs::create_dir_all(old.join("save/slot_00")).unwrap();
        std::fs::write(old.join("save/slot_00/file"), b"old save").unwrap();
        std::fs::create_dir_all(old.join("translated_shaders")).unwrap();
        std::fs::create_dir_all(new.join("translated_shaders")).unwrap();
        move_old_data(&old, &new);
        assert_eq!(std::fs::read(new.join("save/slot_00/file")).unwrap(), b"old save");
        assert!(old.join("translated_shaders").is_dir(), "an entry the new directory has stays where it was");
        std::fs::remove_dir(old.join("translated_shaders")).unwrap();
        move_old_data(&old, &new);
        assert!(!old.exists(), "the old directory goes once empty");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
