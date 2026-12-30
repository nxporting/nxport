// The Changes window: everything the mod changes in the game, and what is not saved yet: the entries of each map file, the
// terrain, actor parameters and other files. A click goes to a change; Revert takes it out of the mod.

use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};

use dear_imgui_rs::Ui;

use crate::profile::engines::modulesystem::engine::banc::bcett;
use crate::profile::libs::byaml::byml::Byml;
use crate::profile::engines::modulesystem::editor::document::{self, Document};
use crate::profile::engines::modulesystem::editor::changes::mod_changes::{self, Changes, EntryChange, FileChange, Kind, RailChange, What};
use crate::horizon::fs::mod_writer::{ModBuilder, Project};

/// What was clicked, for the editor to do.
pub enum Ask {
    /// Select the entry (its hash), where its map file is loaded.
    Select(u64),
    /// Take the entry's changes back: those it has in the mod, and those not saved.
    Revert { hash: u64, saved: Vec<EntryChange> },
    RevertFile(FileChange),
}

#[derive(Default)]
pub struct Panel {
    search: String,
    /// The mod's changes as last read, and the reading under way.
    read: Option<Result<Changes, String>>,
    reading: Option<Receiver<Result<Changes, String>>>,
    /// The mod (its folder) that was read; None to read it again.
    of: Option<std::path::PathBuf>,
}

/// A line of the list: an entry of a map file, with what changed in it.
struct Row<'a> {
    hash: u64,
    label: &'a str,
    what: String,
    unsaved: bool,
    saved: Vec<&'a EntryChange>,
}

/// What is not saved besides the document's entries.
pub struct Unsaved {
    pub terrain: bool,
    /// Files in the actors' and scenes' packs, and the others.
    pub in_packs: Vec<String>,
    pub files: Vec<String>,
}

impl Panel {
    /// The mod changed (saved, or a change taken out of it): it is read again.
    pub fn read_again(&mut self) {
        self.of = None;
    }

    /// Reads the mod with `staged` in it where that was not done yet, on a thread of its own.
    fn update(&mut self, project: &Project, staged: &ModBuilder) {
        if let Some(got) = self.reading.as_ref().and_then(|r| r.try_recv().ok()) {
            self.reading = None;
            self.read = Some(got);
        }
        if self.reading.is_some() || project.dir.is_none() || self.of == project.dir {
            return;
        }
        self.of = project.dir.clone();
        let (project, staged) = (project.clone(), staged.clone());
        let (done, answer) = channel();
        std::thread::spawn(move || {
            let _ = done.send(mod_changes::read_with(&project, &staged, &|path| bcett::shipped(&project.romfs, path)));
        });
        self.reading = Some(answer);
    }

    /// The Problems window: what would not work in the mod; a click goes to the entry it is about.
    pub fn problems(&mut self, ui: &Ui, project: &Project, staged: &ModBuilder) -> Option<Ask> {
        self.update(project, staged);
        let found = match &self.read {
            None => {
                ui.text_disabled("Reading the mod...");
                return None;
            }
            Some(Err(e)) => {
                ui.text_colored([1.0, 0.5, 0.4, 1.0], e.as_str());
                return None;
            }
            Some(Ok(c)) => &c.problems,
        };
        if found.is_empty() {
            ui.text_disabled("Nothing found in what is saved.");
        }
        let mut ask = None;
        for (i, p) in found.iter().enumerate() {
            let Some((file, hash)) = &p.entry else {
                ui.text_wrapped(&p.text);
                continue;
            };
            if ui.selectable(format!("{}###problem{i}", p.text)) {
                ask = Some(Ask::Select(*hash));
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(file);
            }
        }
        ask
    }

    pub fn draw(&mut self, ui: &Ui, doc: &Document, project: &Project, staged: &ModBuilder, unsaved: &Unsaved) -> Option<Ask> {
        self.update(project, staged);
        ui.set_next_item_width(-1.0);
        ui.input_text("##changes_find", &mut self.search).hint("Search").build();
        let none = Changes::default();
        let changes = match &self.read {
            None => {
                ui.text_disabled("Reading the mod...");
                &none
            }
            Some(Err(e)) => {
                ui.text_colored([1.0, 0.5, 0.4, 1.0], e.as_str());
                &none
            }
            Some(Ok(c)) => c,
        };
        let needle = self.search.to_lowercase();
        let shown = |text: &str| needle.is_empty() || text.to_lowercase().contains(&needle);
        let mut ask = None;
        ui.child_window("changes_list").build(ui, || {
            let files = rows(changes, doc);
            for (file, rows) in &files {
                let rows: Vec<&Row> = rows.iter().filter(|r| shown(r.label) || shown(file)).collect();
                if rows.is_empty() {
                    continue;
                }
                let Some(_node) = ui.tree_node_config(format!("{} ({})###{file}", map_name(file), rows.len())).default_open(true).push() else { continue };
                for r in rows {
                    let _id = ui.push_id(format!("{:x}", r.hash).as_str());
                    if ui.small_button("Revert") {
                        ask = Some(Ask::Revert { hash: r.hash, saved: r.saved.iter().map(|&c| c.clone()).collect() });
                    }
                    ui.same_line();
                    if ui.selectable_config(format!("{} {}  {}###row", if r.unsaved { "*" } else { " " }, r.label, r.what)).build() {
                        ask = Some(Ask::Select(r.hash));
                    }
                    if ui.is_item_hovered() {
                        ui.tooltip_text(format!("{file}\n{:#018x}", r.hash));
                    }
                }
            }
            // Files, by what they are; those written only because of another change last, folded.
            let groups = [
                ("Terrain", Kind::Terrain),
                ("Actors and scenes", Kind::Pack),
                ("Map files that cannot be compared", Kind::Map),
                ("Code", Kind::Exefs),
                ("Other files", Kind::Replaced),
            ];
            for (title, kind) in groups {
                let listed: Vec<&FileChange> = changes.files.iter().filter(|f| !f.consequence && f.kind == kind && shown(&f.path)).collect();
                let more: Vec<String> = match kind {
                    Kind::Terrain if unsaved.terrain => vec!["sculpted or painted ground".to_string()],
                    Kind::Pack => unsaved.in_packs.iter().filter(|t| shown(t)).cloned().collect(),
                    Kind::Replaced => unsaved.files.iter().filter(|t| shown(t)).cloned().collect(),
                    _ => Vec::new(),
                };
                if listed.is_empty() && more.is_empty() {
                    continue;
                }
                let Some(_node) = ui.tree_node_config(format!("{title} ({})###{title}", listed.len() + more.len())).default_open(kind != Kind::Terrain).push() else { continue };
                for line in &more {
                    ui.text(format!("* {line}"));
                }
                for f in listed {
                    let _id = ui.push_id(f.path.as_str());
                    if ui.small_button("Revert") {
                        ask = Some(Ask::RevertFile(f.clone()));
                    }
                    ui.same_line();
                    ui.text(f.path.strip_prefix("romfs/").unwrap_or(&f.path));
                    if let Some(note) = &f.note {
                        ui.same_line();
                        ui.text_disabled(note);
                    }
                }
            }
            let consequences: Vec<&FileChange> = changes.files.iter().filter(|f| f.consequence).collect();
            if !consequences.is_empty() {
                if let Some(_node) = ui.tree_node(format!("Written because of these ({})###consequences", consequences.len())) {
                    for f in consequences {
                        ui.text_disabled(f.path.strip_prefix("romfs/").unwrap_or(&f.path));
                    }
                }
            }
            if self.read.is_some() && files.is_empty() && changes.files.is_empty() && !unsaved.terrain && unsaved.in_packs.is_empty() && unsaved.files.is_empty() {
                ui.text_disabled("The mod changes nothing yet.");
            }
        });
        ask
    }
}

/// The map files' lines: an entry's changes in the mod, and with them those not saved.
fn rows<'a>(changes: &'a Changes, doc: &'a Document) -> BTreeMap<&'a str, Vec<Row<'a>>> {
    let mut files: BTreeMap<&str, Vec<Row>> = BTreeMap::new();
    for c in &changes.entries {
        let rows = files.entry(&c.file).or_default();
        match rows.iter_mut().find(|r| r.hash == c.hash && c.hash != 0) {
            Some(r) => {
                r.what = format!("{}, {}", r.what, described(&c.what));
                r.saved.push(c);
            }
            None => rows.push(Row { hash: c.hash, label: &c.label, what: described(&c.what), unsaved: false, saved: vec![c] }),
        }
    }
    for (hash, item) in doc.changed_entries() {
        let rows = files.entry(item.entry.as_ref().map_or("", |e| e.file.as_str())).or_default();
        let what = match (item.exists_saved, item.exists_now) {
            (false, _) => "added",
            (_, false) => "removed",
            _ if item.now != item.saved => "moved",
            _ => "changed",
        };
        match rows.iter_mut().find(|r| r.hash == hash) {
            Some(r) => {
                r.unsaved = true;
                if !item.exists_now {
                    r.what = what.to_string();
                }
            }
            None => rows.push(Row { hash, label: &item.label, what: what.to_string(), unsaved: true, saved: Vec::new() }),
        }
    }
    files
}

fn described(what: &What) -> String {
    match what {
        What::Moved => "moved".to_string(),
        What::Added => "added".to_string(),
        What::Removed => "removed".to_string(),
        What::Changed(fields) => format!("changed {}", fields.join(", ")),
        What::Rail(RailChange::Added) => "rail added".to_string(),
        What::Rail(RailChange::Removed) => "rail removed".to_string(),
        What::Rail(RailChange::Changed) => "rail changed".to_string(),
        What::Section(name) => format!("section {name}"),
    }
}

/// A map file's name without its folders' root and extension.
fn map_name(file: &str) -> &str {
    let name = file.strip_prefix("Banc/").unwrap_or(file);
    name.strip_suffix(".bcett.byml").unwrap_or(name)
}

/// Takes the changes of the entry `hash` back in the document, as edits that can be undone: `saved` are those the mod has.
/// Err(None) if the document does not hold the entry and cannot, Err with why if it cannot now.
pub fn revert(doc: &mut Document, hash: u64, saved: &[EntryChange], project: &Project) -> Result<(), Option<String>> {
    if saved.iter().any(|c| matches!(c.what, What::Rail(_) | What::Section(_) | What::Removed)) {
        return Err(None);
    }
    if !doc.holds(hash) && doc.select_entry(hash, project).is_none() {
        return Err(None);
    }
    if saved.iter().any(|c| c.what == What::Added) || doc.is_new(hash) {
        doc.remove(hash);
        return Ok(());
    }
    if !doc.fields_read(hash) && saved.iter().any(|c| matches!(c.what, What::Changed(_))) {
        return Err(Some("Its map file is being read: revert it again in a moment".to_string()));
    }
    // What was not saved first, then what the mod has.
    doc.to_saved(hash);
    for c in saved {
        let Some(before) = &c.before else { continue };
        match &c.what {
            What::Moved => {
                let placed = doc.placement(&c.file);
                doc.set(hash, mod_changes::transform_of(before).in_world(&placed), false);
            }
            What::Changed(fields) => {
                for f in fields.iter().filter(|f| !document::NOT_FIELDS.contains(&f.as_str())) {
                    doc.set_field(hash, f, before.get(f).cloned() as Option<Byml>);
                }
            }
            _ => {}
        }
    }
    Ok(())
}
