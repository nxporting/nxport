// The files open in the Documents window: each read from where the game finds it (loose, or in an archive), shown as what
// it is (a BYML document, messages, a texture, or its bytes) and, changed, written back there with Save.

use std::collections::BTreeSet;
use std::sync::mpsc::Receiver;

use crate::horizon::fs::mod_writer::{game_path, ModBuilder, Project};
use crate::profile::libs::{agl::texture_data::TextureFile, lms::message::Msbt, sead::archive_writer};

use crate::profile::engines::modulesystem::ares::param_registry;
use crate::profile::libs::byaml::byml::{self, Byml};

/// A file: the archive that holds it (a RomFS path without ".zs"; None: loose), and its path.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Key {
    pub archive: Option<String>,
    pub path: String,
}

impl Key {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// How a file is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Form {
    Byml,
    Messages,
    Texture,
    Bytes,
}

impl Form {
    pub fn label(self) -> &'static str {
        match self {
            Form::Byml => "BYML",
            Form::Messages => "Messages",
            Form::Texture => "Texture",
            Form::Bytes => "Bytes",
        }
    }

    /// The forms a file of this name has, the most particular first.
    pub fn of(path: &str) -> &'static [Form] {
        match game_path(path).rsplit('.').next().unwrap_or_default() {
            "byml" | "bgyml" | "byaml" => &[Form::Byml, Form::Bytes],
            "msbt" => &[Form::Messages, Form::Bytes],
            "txtg" | "bntx" => &[Form::Texture, Form::Bytes],
            _ => &[Form::Bytes],
        }
    }
}

pub enum Content {
    Byml(Byml),
    Messages(Msbt),
    Texture(TextureFile),
    Bytes(Vec<u8>),
}

impl Content {
    pub fn read(bytes: Vec<u8>, form: Form) -> Result<Content, String> {
        Ok(match form {
            Form::Byml => Content::Byml(byml::parse(&bytes)?),
            Form::Messages => Content::Messages(Msbt::read(&bytes)?),
            Form::Texture => Content::Texture(TextureFile::read(bytes)?),
            Form::Bytes => Content::Bytes(bytes),
        })
    }

    pub fn write(&self) -> Vec<u8> {
        match self {
            Content::Byml(d) => byml::write(d),
            Content::Messages(m) => m.write(),
            Content::Texture(t) => t.write(),
            Content::Bytes(b) => b.clone(),
        }
    }
}

/// A window that has documents of its own beside the Documents window's tabs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Holder {
    Actor,
    Systems,
}

pub struct Document {
    pub key: Key,
    pub form: Form,
    /// The file as it was read or last saved.
    pub read: Vec<u8>,
    pub content: Result<Content, String>,
    /// The number of the change it is as now; `saved` is that of the last save.
    revision: u64,
    saved: u64,
    /// In a tab. A changed document whose tab was closed stays, to be saved.
    pub shown: bool,
    /// The windows that have it.
    held: BTreeSet<Holder>,
    /// The change the game was last shown.
    told: u64,
    /// The number of the last change.
    last: u64,
    /// The file after each change, with its number, oldest first, from before the first; `at` is the one it is as now.
    states: Vec<(Vec<u8>, u64)>,
    at: usize,
    /// It was changed since that one: a change that goes on.
    changing: bool,
}

impl Document {
    fn new(key: Key, form: Form, bytes: Vec<u8>) -> Document {
        let content = Content::read(bytes.clone(), form);
        Document { key, form, read: bytes, content, revision: 0, saved: 0, shown: true, held: BTreeSet::new(), told: 0, last: 0, states: Vec::new(), at: 0, changing: false }
    }

    pub fn changed(&self) -> bool {
        self.revision != self.saved
    }

    /// Changes with the content.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The content was changed; changes until `end_change` are one.
    pub fn touch(&mut self) {
        if self.states.is_empty() {
            self.states.push((self.read.clone(), self.revision));
        }
        self.last += 1;
        self.revision = self.last;
        self.changing = true;
    }

    /// Has the game take a parameter file's changes, where it can.
    fn tell_game(&mut self) {
        if std::mem::replace(&mut self.told, self.revision) == self.revision || !self.key.path.ends_with(".bgyml") {
            return;
        }
        param_registry::show(&self.key.path, self.bytes());
    }

    /// Ends a change. Whether there was one.
    fn end_change(&mut self) -> bool {
        if !std::mem::take(&mut self.changing) {
            return false;
        }
        self.states.truncate(self.at + 1);
        self.states.push((self.bytes(), self.revision));
        self.at += 1;
        true
    }

    /// Takes the last change back, or with `again` makes the next one taken back again. Whether there was one.
    fn step(&mut self, again: bool) -> bool {
        let to = if again { Some(self.at + 1) } else { self.at.checked_sub(1) };
        let Some((bytes, revision)) = to.and_then(|t| self.states.get(t)) else { return false };
        (self.content, self.revision) = (Content::read(bytes.clone(), self.form), *revision);
        self.at = to.unwrap_or_default();
        true
    }

    /// The file as it is now.
    pub fn bytes(&self) -> Vec<u8> {
        match &self.content {
            Ok(c) if self.changed() => c.write(),
            _ => self.read.clone(),
        }
    }

    /// Shows the file as it is now in another form.
    pub fn show_as(&mut self, form: Form) {
        if form != self.form {
            let now = self.bytes();
            // A file that is not readable that way keeps the form it is in where it has changes.
            match Content::read(now, form) {
                Err(e) if !self.changed() => self.content = Err(e),
                Err(_) => return,
                Ok(c) => self.content = Ok(c),
            }
            self.form = form;
        }
    }

    /// Puts `bytes` in the file's place, if they are such a file.
    pub fn replace(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        // What it is by its name, whatever it is shown as.
        Content::read(bytes.clone(), Form::of(&self.key.path)[0])?;
        self.content = Ok(Content::read(bytes, self.form)?);
        self.touch();
        Ok(())
    }

    /// The file as it was read or last saved again.
    pub fn revert(&mut self) {
        self.touch();
        self.content = Content::read(self.read.clone(), self.form);
        self.revision = self.saved;
    }
}

/// A changed file for Save, and the change it is.
pub struct Change {
    pub key: Key,
    pub bytes: Vec<u8>,
    revision: u64,
}

type Loaded = (Key, Form, Result<Vec<u8>, String>);

#[derive(Default)]
pub struct Documents {
    pub open: Vec<Document>,
    asked: Vec<Receiver<Loaded>>,
    /// The document to bring to the front.
    pub front: Option<Key>,
    /// The files that did not open since the last time all asked for had been read, and why.
    pub errors: Vec<String>,
}

impl Documents {
    /// Opens the file at `key` (or brings it to the front, open already), shown as `form` or as what it is.
    pub fn open(&mut self, key: Key, form: Option<Form>, staged: &ModBuilder, project: Project) {
        if !self.loading() {
            self.errors.clear();
        }
        if let Some(d) = self.open.iter_mut().find(|d| d.key == key) {
            d.shown = true;
            if let Some(form) = form {
                d.show_as(form);
            }
            self.front = Some(key);
            return;
        }
        let form = form.unwrap_or(Form::of(&key.path)[0]);
        let staged = staged.clone();
        let (done, answer) = std::sync::mpsc::channel();
        crate::profile::game_thread::post(move || {
            let bytes = load(&staged, &project, &key);
            let _ = done.send((key, form, bytes));
        });
        self.asked.push(answer);
    }

    /// Has these files (each with what an edit of it starts from) for a window, instead of those it had before.
    pub fn hold(&mut self, holder: Holder, files: Vec<(Key, Vec<u8>)>) {
        self.open.iter_mut().for_each(|d| drop(d.held.remove(&holder)));
        for (key, bytes) in files {
            if let Some(d) = self.open.iter_mut().find(|d| d.key == key) {
                d.held.insert(holder);
                continue;
            }
            let form = Form::of(&key.path)[0];
            self.open.push(Document { shown: false, held: [holder].into(), ..Document::new(key, form, bytes) });
        }
    }

    pub fn loading(&self) -> bool {
        !self.asked.is_empty()
    }

    /// Takes the files that were read.
    pub fn update(&mut self) {
        let (mut got, open, errors, front) = (Vec::new(), &self.open, &mut self.errors, &mut self.front);
        self.asked.retain(|a| match a.try_recv() {
            Ok((key, form, Ok(bytes))) => {
                *front = Some(key.clone());
                if !open.iter().chain(&got).any(|d: &Document| d.key == key) {
                    got.push(Document::new(key, form, bytes));
                }
                false
            }
            Ok((key, _, Err(e))) => {
                errors.push(format!("{}: {e}", key.path));
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        self.open.append(&mut got);
        self.open.retain(|d| d.shown || !d.held.is_empty() || d.changed() || !d.states.is_empty());
        self.open.iter_mut().for_each(Document::tell_game);
    }

    /// Ends the changes under way. Returns the files changed.
    pub fn end_changes(&mut self) -> Vec<Key> {
        self.open.iter_mut().filter_map(|d| d.end_change().then(|| d.key.clone())).collect()
    }

    /// Takes the last change of the file `key` back, or with `again` makes the next one again, and brings it to the front where
    /// it is shown. Whether there was one.
    pub fn step(&mut self, key: &Key, again: bool) -> bool {
        let Some(d) = self.open.iter_mut().find(|d| d.key == *key) else { return false };
        if d.shown {
            self.front = Some(key.clone());
        }
        d.step(again)
    }

    /// The changes taken back cannot be made again.
    pub fn forget_undone(&mut self) {
        self.open.iter_mut().for_each(|d| d.states.truncate(d.at + 1));
    }

    pub fn changes(&self) -> Vec<Change> {
        let of = |d: &Document| Change { key: d.key.clone(), bytes: d.bytes(), revision: d.revision };
        self.open.iter().filter(|d| d.changed()).map(of).collect()
    }

    /// Save took `changes`; what was changed since stays to be saved.
    pub fn saved(&mut self, changes: Vec<Change>) {
        for c in changes {
            if let Some(d) = self.open.iter_mut().find(|d| d.key == c.key) {
                d.saved = c.revision;
                d.read = c.bytes;
            }
        }
    }

    /// Closes the documents without changes that `gone` names: the files may be others now.
    pub fn close_unchanged(&mut self, gone: impl Fn(&Key) -> bool) {
        self.open.retain(|d| d.changed() || !gone(&d.key));
    }
}

/// Whether the game ships the loose file `path` as it is, not compressed.
pub fn ships_plain(project: &Project, path: &str) -> bool {
    let at = |p: String| project.romfs.join(p).is_file();
    at(path.to_string()) && !at(format!("{path}.zs"))
}

/// The file at `key` as an edit starts from it: as staged, as saved in the mod, else as the game finds it. On the game's
/// main thread.
pub fn load(staged: &ModBuilder, project: &Project, key: &Key) -> Result<Vec<u8>, String> {
    if let Some(archive) = &key.archive {
        let held = crate::profile::engines::modulesystem::ares::file_to_edit(staged, project, archive).ok_or_else(|| format!("{archive} not found"))?;
        return archive_writer::file(&held, &key.path)?.ok_or_else(|| format!("not in {archive}"));
    }
    if ships_plain(project, &key.path) {
        if let Some(bytes) = project.mod_file(staged, &format!("romfs/{}", key.path)) {
            return Ok(bytes);
        }
        let at = crate::horizon::fs::romfs::romfs_path(&key.path);
        return std::fs::read(&at).map_err(|e| e.to_string());
    }
    crate::profile::engines::modulesystem::ares::file_to_edit(staged, project, &key.path).ok_or_else(|| "the game does not load it".to_string())
}

/// The files `paths` of `archive` as an edit starts from them. On the game's main thread.
pub fn load_all(staged: &ModBuilder, project: &Project, archive: &str, paths: &[String]) -> Result<Vec<(Key, Vec<u8>)>, String> {
    let held = crate::profile::engines::modulesystem::ares::file_to_edit(staged, project, archive).ok_or_else(|| format!("{archive} not found"))?;
    let (files, _) = archive_writer::read(&held).map_err(|e| format!("{e} ({archive})"))?;
    let of = |f: archive_writer::File| paths.contains(&f.name).then(|| (Key { archive: Some(archive.to_string()), path: f.name }, f.data));
    Ok(files.into_iter().filter_map(of).collect())
}

/// Adds a changed file to `staged`, in its place. On the game's main thread.
pub fn stage(staged: &mut ModBuilder, project: &Project, change: &Change) -> Result<(), String> {
    let Key { archive, path } = &change.key;
    if crate::profile::engines::modulesystem::editor::files::assets::Kind::of(path) == crate::profile::engines::modulesystem::editor::files::assets::Kind::Map {
        return crate::profile::engines::modulesystem::engine::banc::bcett::stage(staged, project, path, &byml::parse(&change.bytes)?);
    }
    crate::profile::engines::modulesystem::editor::files::asset_save::stage_bytes(staged, project, archive.as_deref(), path, change.bytes.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(path: &str, bytes: Vec<u8>) -> Document {
        Document::new(Key { archive: None, path: path.to_string() }, Form::of(path)[0], bytes)
    }

    fn data(n: i32) -> Vec<u8> {
        byml::write(&Byml::Dict([("N".to_string(), Byml::I32(n))].into()))
    }

    #[test]
    fn a_change_made_while_saving_stays() {
        let mut d = Documents { open: vec![document("A.byml", data(1))], ..Default::default() };
        assert!(d.changes().is_empty());
        d.open[0].replace(data(2)).unwrap();
        let saving = d.changes();
        d.open[0].replace(data(3)).unwrap();
        d.saved(saving);
        assert!(d.open[0].changed());
        let saving = d.changes();
        assert_eq!(saving[0].bytes, data(3));
        d.saved(saving);
        assert!(!d.open[0].changed());
        assert_eq!(d.open[0].bytes(), data(3));
    }

    #[test]
    fn changes_go_back_and_come_again() {
        let mut docs = Documents { open: vec![document("A.byml", data(1))], ..Default::default() };
        let key = docs.open[0].key.clone();
        for n in [2, 3] {
            docs.open[0].replace(data(n)).unwrap();
            assert_eq!(docs.end_changes(), [key.clone()]);
        }
        let saving = docs.changes();
        docs.saved(saving);
        docs.open[0].revert();
        docs.open[0].replace(data(4)).unwrap();
        docs.open[0].replace(data(5)).unwrap();
        assert_eq!((docs.end_changes().len(), docs.end_changes().len()), (1, 0), "what goes on is one change");
        let mut step = |again| {
            assert!(docs.step(&key, again));
            (docs.open[0].bytes(), docs.open[0].changed())
        };
        assert_eq!(step(false), (data(3), false), "as saved");
        assert_eq!(step(false), (data(2), true));
        assert_eq!(step(false), (data(1), true), "the mod has another");
        assert_eq!((step(true), step(true), step(true)), ((data(2), true), (data(3), false), (data(5), true)));
        assert!(!docs.step(&key, true));
        docs.step(&key, false);
        docs.forget_undone();
        assert!(!docs.step(&key, true));
    }

    #[test]
    fn replaced_only_by_such_a_file() {
        let mut d = document("A.byml", data(1));
        d.show_as(Form::Bytes);
        assert!(d.replace(b"something else".to_vec()).is_err());
        assert!(!d.changed());
        d.replace(data(2)).unwrap();
        d.show_as(Form::Byml);
        assert!(matches!(&d.content, Ok(Content::Byml(b)) if b.get("N") == Some(&Byml::I32(2))));
        d.revert();
        assert_eq!((d.changed(), d.bytes()), (false, data(1)));
    }

    #[test]
    fn a_closed_document_with_changes_stays() {
        let mut d = Documents { open: vec![document("A.byml", data(1)), document("B.byml", data(1))], ..Default::default() };
        d.open[0].replace(data(2)).unwrap();
        d.open.iter_mut().for_each(|d| d.shown = false);
        d.update();
        assert_eq!(d.open.len(), 1);
        assert_eq!(d.open[0].key.path, "A.byml");
    }
}
