// What a save mount held at its last commit. A game's writes to a save last only once it commits them: until then the files
// they replace are kept in a folder of the save, and a mount that finds some there puts them back (the run before ended
// between a write and its commit).
//
// The folder has a list and the kept files. A line is added to the list, and the kept file is whole, before the change it
// stands for is made; a commit removes the list first. So whatever is cut short, the list tells what to put back.
//
// What putting back replaces is not deleted: the last lot is in <mount>.taken_back beside the mount's journal.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

/// The folder in the save that holds the journals, one per mount. The game does not see it.
pub(super) const FOLDER: &str = ".uncommitted";
const LIST: &str = "list";
/// The folder in a journal that what is taken back is moved to.
const TAKEN: &str = "taken";

/// The changes of one mount since its last commit.
pub(super) struct Journal {
    /// The folder the listed paths are in.
    root: PathBuf,
    dir: PathBuf,
    list: Option<File>,
    seen: HashSet<PathBuf>,
}

/// What was at a path: nothing, a folder, or a file (kept under its line's number).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Was {
    Nothing,
    Folder,
    File,
}

impl Journal {
    /// The journal of `mount`, whose files are in `root`. Puts back what is not committed; returns how many paths that were.
    /// A journal that cannot be put back is moved to <mount>.unread: left in place, a later run would put its old files over
    /// what was saved since.
    pub fn open(root: &Path, mount: &str) -> io::Result<(Self, usize)> {
        let dir = root.join(FOLDER).join(mount);
        let mut journal = Journal { root: root.to_path_buf(), dir, list: None, seen: HashSet::new() };
        match journal.discard() {
            Ok(n) => Ok((journal, n)),
            Err(e) => {
                let unread = journal.beside("unread");
                remove(&unread)?;
                fs::rename(&journal.dir, unread)?;
                Err(e)
            }
        }
    }

    /// Puts back what is not committed; returns how many paths that were.
    pub fn discard(&mut self) -> io::Result<usize> {
        self.list = None;
        self.seen.clear();
        self.put_back()
    }

    fn beside(&self, ending: &str) -> PathBuf {
        self.dir.with_extension(ending)
    }

    /// To be called before anything at `path` is made, written, resized, removed or renamed (both names of a rename).
    pub fn before_change(&mut self, path: &Path) -> io::Result<()> {
        let Ok(at) = path.strip_prefix(&self.root).map(Path::to_path_buf) else { return Ok(()) };
        // A path that leads out of the save is none of its files. A path listed stands for all that was in it.
        if at.components().any(|c| !matches!(c, Component::Normal(_))) || at.ancestors().any(|a| self.seen.contains(a)) {
            return Ok(());
        }
        let was = match fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() => Was::Folder,
            Ok(_) => Was::File,
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Was::Nothing,
            Err(e) => return Err(e),
        };
        // What is in a folder goes or moves with it. Its own line comes last: until then its insides stand for themselves.
        if was == Was::Folder {
            for entry in fs::read_dir(path)? {
                self.before_change(&entry?.path())?;
            }
        }
        let name = at.to_str().filter(|n| !n.contains('\n')).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        if self.list.is_none() {
            fs::create_dir_all(&self.dir)?;
            self.list = Some(OpenOptions::new().create(true).append(true).open(self.dir.join(LIST))?);
        }
        if was == Was::File {
            let kept = self.dir.join(self.seen.len().to_string());
            copy_whole(path, &kept)?;
        }
        let kind = match was {
            Was::Nothing => 'n',
            Was::Folder => 'd',
            Was::File => 'f',
        };
        let list = self.list.as_mut().expect("opened above");
        list.write_all(format!("{kind}{} {name}\n", self.seen.len()).as_bytes())?;
        list.sync_data()?;
        self.seen.insert(at);
        Ok(())
    }

    /// The changes last.
    pub fn commit(&mut self) -> io::Result<()> {
        self.list = None;
        self.seen.clear();
        self.clear()
    }

    /// Removes the list, then the kept files. What was taken back stays, in place of the lot before.
    fn clear(&self) -> io::Result<()> {
        match fs::remove_file(self.dir.join(LIST)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let taken = self.dir.join(TAKEN);
        if taken.exists() {
            let last = self.beside("taken_back");
            remove(&last)?;
            fs::rename(taken, last)?;
        }
        match fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn put_back(&self) -> io::Result<usize> {
        let text = match fs::read(self.dir.join(LIST)) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.clear()?;
                return Ok(0);
            }
            Err(e) => return Err(e),
        };
        // A last line without its end was cut short: its change was not made.
        let whole = text.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "the list of uncommitted changes cannot be read");
        let mut lines = Vec::new();
        for line in std::str::from_utf8(&text[..whole]).map_err(|_| bad())?.lines() {
            let (head, name) = line.split_once(' ').ok_or_else(bad)?;
            let was = match head.as_bytes().first() {
                Some(b'n') => Was::Nothing,
                Some(b'd') => Was::Folder,
                Some(b'f') => Was::File,
                _ => return Err(bad()),
            };
            lines.push((was, head[1..].to_string(), self.root.join(name), self.dir.join(TAKEN).join(name)));
        }
        // Folders before what was in them: all that was is listed.
        lines.sort_by_key(|l| l.2.components().count());
        for (was, kept, path, taken) in &lines {
            // Taken already: this was cut short before, and what is at the path is part of the file put back.
            if fs::symlink_metadata(path).is_ok() && fs::symlink_metadata(taken).is_err() {
                fs::create_dir_all(taken.parent().expect("in the journal"))?;
                fs::rename(path, taken)?;
            }
            remove(path)?;
            match was {
                Was::Nothing => {}
                Was::Folder => fs::create_dir_all(path)?,
                Was::File => {
                    copy_whole(&self.dir.join(kept), path)?;
                }
            }
        }
        self.clear()?;
        Ok(lines.len())
    }
}

/// Copies a file and has the copy on the disk before it returns. (Windows writes out only through a handle opened to write.)
fn copy_whole(from: &Path, to: &Path) -> io::Result<()> {
    let mut from = File::open(from)?;
    let mut to = File::create(to)?;
    io::copy(&mut from, &mut to)?;
    to.set_permissions(from.metadata()?.permissions())?;
    to.sync_all()
}

/// Removes what is at `path`, if anything is.
fn remove(path: &Path) -> io::Result<()> {
    let gone = match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match gone {
        Err(e) if !matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Save(PathBuf);

    impl Save {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("nxport_journal_{}_{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("slot")).unwrap();
            fs::write(dir.join("slot/a"), "a1").unwrap();
            fs::write(dir.join("slot/b"), "b1").unwrap();
            Save(dir)
        }

        fn open(&self) -> (Journal, usize) {
            Journal::open(&self.0, "save").unwrap()
        }

        /// Every path but the journal's (parted by /), with the contents of files.
        fn all(&self) -> BTreeMap<String, Option<String>> {
            fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Option<String>>) {
                for e in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                    let name = e.strip_prefix(root).unwrap().to_str().unwrap().replace(std::path::MAIN_SEPARATOR, "/");
                    if name == FOLDER {
                        continue;
                    }
                    let dir = e.is_dir();
                    out.insert(name, (!dir).then(|| fs::read_to_string(&e).unwrap()));
                    if dir {
                        walk(root, &e, out);
                    }
                }
            }
            let mut out = BTreeMap::new();
            walk(&self.0, &self.0, &mut out);
            out
        }

        fn write(&self, j: &mut Journal, name: &str, text: &str) {
            j.before_change(&self.0.join(name)).unwrap();
            fs::write(self.0.join(name), text).unwrap();
        }
    }

    impl Drop for Save {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn uncommitted_writes_are_put_back() {
        let s = Save::new("writes");
        let was = s.all();
        let (mut j, n) = s.open();
        assert_eq!(n, 0);
        s.write(&mut j, "slot/a", "a2");
        s.write(&mut j, "slot/a", "a3");
        s.write(&mut j, "slot/new", "n");
        drop(j);
        assert_eq!(s.open().1, 2);
        assert_eq!(s.all(), was);
        assert_eq!(s.open().1, 0);
    }

    #[test]
    fn what_is_taken_back_is_kept_beside() {
        let s = Save::new("taken");
        let (mut j, _) = s.open();
        s.write(&mut j, "slot/a", "a2");
        s.write(&mut j, "slot/new", "n");
        assert_eq!(j.discard().unwrap(), 2);
        let taken = s.0.join(FOLDER).join("save.taken_back/slot");
        assert_eq!(fs::read_to_string(taken.join("a")).unwrap(), "a2");
        assert_eq!(fs::read_to_string(taken.join("new")).unwrap(), "n");
        // The journal goes on after it.
        s.write(&mut j, "slot/a", "a3");
        j.commit().unwrap();
        assert_eq!(s.open().1, 0);
        assert_eq!(s.all()["slot/a"].as_deref(), Some("a3"));
    }

    #[test]
    fn a_journal_that_cannot_be_read_never_comes_back() {
        let s = Save::new("unread");
        let (mut j, _) = s.open();
        s.write(&mut j, "slot/a", "a2");
        drop(j);
        fs::write(s.0.join(FOLDER).join("save").join(LIST), "?\n").unwrap();
        assert!(Journal::open(&s.0, "save").is_err());
        assert_eq!(s.open().1, 0);
        assert_eq!(s.all()["slot/a"].as_deref(), Some("a2"));
        assert!(s.0.join(FOLDER).join("save.unread/0").exists());
    }

    #[test]
    fn committed_writes_last_and_later_ones_do_not() {
        let s = Save::new("commit");
        let (mut j, _) = s.open();
        s.write(&mut j, "slot/a", "a2");
        j.commit().unwrap();
        let was = s.all();
        s.write(&mut j, "slot/a", "a3");
        s.write(&mut j, "slot/b", "b3");
        drop(j);
        s.open();
        assert_eq!(s.all(), was);
        assert_eq!(was["slot/a"].as_deref(), Some("a2"));
    }

    #[test]
    fn a_removed_or_renamed_folder_comes_back() {
        let s = Save::new("folders");
        fs::create_dir_all(s.0.join("slot/deep/empty")).unwrap();
        fs::write(s.0.join("slot/deep/c"), "c1").unwrap();
        let was = s.all();
        let (mut j, _) = s.open();
        j.before_change(&s.0.join("slot")).unwrap();
        j.before_change(&s.0.join("moved")).unwrap();
        fs::rename(s.0.join("slot"), s.0.join("moved")).unwrap();
        s.write(&mut j, "moved/a", "a2");
        s.write(&mut j, "slot", "a file where the folder was");
        drop(j);
        s.open();
        assert_eq!(s.all(), was);
    }

    #[test]
    fn folders_that_change_places_come_back() {
        let s = Save::new("swap");
        fs::create_dir_all(s.0.join("other")).unwrap();
        fs::write(s.0.join("other/x"), "x1").unwrap();
        let was = s.all();
        let (mut j, _) = s.open();
        for name in ["slot", "other", "tmp"] {
            j.before_change(&s.0.join(name)).unwrap();
        }
        for (from, to) in [("slot", "tmp"), ("other", "slot"), ("tmp", "other")] {
            fs::rename(s.0.join(from), s.0.join(to)).unwrap();
        }
        s.write(&mut j, "slot/x", "x2");
        drop(j);
        s.open();
        assert_eq!(s.all(), was);
    }

    #[test]
    fn putting_back_can_be_cut_short() {
        let s = Save::new("twice");
        let was = s.all();
        let (mut j, _) = s.open();
        s.write(&mut j, "slot/a", "a2");
        s.write(&mut j, "slot/new", "n");
        drop(j);
        let folder = s.0.join(FOLDER).join("save");
        let kept: Vec<(PathBuf, Vec<u8>)> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).map(|p| (p.clone(), fs::read(p).unwrap())).collect();
        s.open();
        // The list was still there when the run ended.
        fs::create_dir_all(&folder).unwrap();
        kept.iter().for_each(|(p, bytes)| fs::write(p, bytes).unwrap());
        s.open();
        assert_eq!(s.all(), was);
    }

    #[test]
    fn a_file_replaced_by_a_folder_comes_back() {
        let s = Save::new("kinds");
        let was = s.all();
        let (mut j, _) = s.open();
        j.before_change(&s.0.join("slot/a")).unwrap();
        fs::remove_file(s.0.join("slot/a")).unwrap();
        j.before_change(&s.0.join("slot/a")).unwrap();
        fs::create_dir(s.0.join("slot/a")).unwrap();
        s.write(&mut j, "slot/a/inside", "x");
        drop(j);
        s.open();
        assert_eq!(s.all(), was);
    }

    #[test]
    fn a_line_cut_short_is_of_a_change_not_made() {
        let s = Save::new("cut");
        let (mut j, _) = s.open();
        s.write(&mut j, "slot/a", "a2");
        drop(j);
        let list = s.0.join(FOLDER).join("save").join(LIST);
        let mut f = OpenOptions::new().append(true).open(list).unwrap();
        f.write_all(b"n1 slot/b").unwrap();
        s.open();
        assert_eq!(s.all()["slot/a"].as_deref(), Some("a1"));
        assert_eq!(s.all()["slot/b"].as_deref(), Some("b1"));
    }

    #[test]
    fn a_commit_cut_short_after_the_list_is_a_commit() {
        let s = Save::new("half");
        let (mut j, _) = s.open();
        s.write(&mut j, "slot/a", "a2");
        drop(j);
        fs::remove_file(s.0.join(FOLDER).join("save").join(LIST)).unwrap();
        assert_eq!(s.open().1, 0);
        assert_eq!(s.all()["slot/a"].as_deref(), Some("a2"));
        assert!(!s.0.join(FOLDER).join("save").exists());
    }

    #[test]
    fn paths_out_of_the_save_are_left_alone() {
        let s = Save::new("out");
        let (mut j, _) = s.open();
        j.before_change(&s.0.join("slot/../../elsewhere")).unwrap();
        j.before_change(Path::new("/elsewhere")).unwrap();
        assert!(!s.0.join(FOLDER).exists());
    }
}
