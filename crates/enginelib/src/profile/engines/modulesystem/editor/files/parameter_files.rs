// A parameter file and the files it takes values from ($parent), to edit: the documents of the Documents window, by the
// fields their class has. The Actor and the Systems window show them.

use dear_imgui_rs::Ui;

use super::documents::{self, Content, Document, Documents, Key};
use crate::horizon::fs::mod_writer::{ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::{pack_catalog, param_registry};
use crate::profile::engines::modulesystem::engine::actor::actor_pack::ActorPack;
use crate::profile::engines::modulesystem::pp::typed_param::Fields;
use crate::profile::libs::byaml::byml::Byml;
use crate::profile::libs::byaml::message::field_widget;

/// One parameter file.
pub enum ParamFile {
    /// A document.
    Own(Key),
    /// Not one (its path): in one of the packs the game keeps loaded, or nowhere. Shown, not edited.
    Resident(String, Result<Byml, String>),
}

impl ParamFile {
    pub fn path(&self) -> &str {
        match self {
            ParamFile::Own(key) => &key.path,
            ParamFile::Resident(path, _) => path,
        }
    }

    /// The change its document is as now.
    pub fn revision(&self, docs: &Documents) -> Option<u64> {
        let ParamFile::Own(key) = self else { return None };
        docs.open.iter().find(|d| d.key == *key).map(Document::revision)
    }

    fn document<'a>(&self, docs: &'a mut Documents) -> Option<&'a mut Document> {
        let ParamFile::Own(key) = self else { return None };
        docs.open.iter_mut().find(|d| d.key == *key)
    }
}

/// A file the game has loaded and those it takes values from, nearest first, with the fields the class of each has.
pub struct Loaded {
    pub files: Vec<ParamFile>,
    pub fields: Vec<Fields>,
}

impl Loaded {
    /// The files of the game's object `file`; what an edit of each starts from is added to `read`. On the game's main thread.
    pub fn of(file: u64, staged: &ModBuilder, project: &Project, read: &mut Vec<(Key, Vec<u8>)>) -> Loaded {
        let own = |path: String| {
            let key = super::documents_panel::find(&path).ok_or("The game's packs do not have it.".to_string());
            match key.and_then(|k| Ok((documents::load(staged, project, &k)?, k))) {
                Ok((bytes, key)) => {
                    read.push((key.clone(), bytes));
                    ParamFile::Own(key)
                }
                Err(e) => ParamFile::Resident(path.clone(), ActorPack::resident_doc(&path).ok_or(e)),
            }
        };
        Loaded { files: param_registry::ParamFile::chain_of(file).into_iter().map(own).collect(), fields: param_registry::ParamFile::fields_of(file) }
    }
}

/// A file and the files it takes values from: each a node with its fields. `classes`: the fields each one's class has, where
/// they were asked for.
pub fn chain(ui: &Ui, files: &[ParamFile], classes: &[Fields], docs: &mut Documents) {
    for (i, f) in files.iter().enumerate() {
        let mut document = f.document(docs);
        let path = f.path();
        let class = classes.get(i);
        let _id = ui.push_id(path);
        let edited = document.as_ref().is_some_and(|d| d.changed());
        let label = format!("{}{path}{}###file", if i == 0 { "" } else { "$parent: " }, if edited { " *" } else { "" });
        let Some(_open) = ui.tree_node_config(&label).default_open(i == 0).push() else { continue };
        let packs = pack_catalog::with(|c| c.files.get(path).map_or(0, Vec::len));
        if packs > 1 {
            let reading = if pack_catalog::complete() { "" } else { " so far" };
            ui.text_disabled(format!("In {packs} packs{reading}"));
            if let (true, ParamFile::Own(Key { archive: Some(archive), .. })) = (ui.is_item_hovered(), f) {
                ui.tooltip_text(format!("Other packs hold this file too. Save changes the copy in {archive}."));
            }
        }
        if let ParamFile::Resident(_, doc) = f {
            ui.text_disabled(match pack_catalog::complete() {
                true => "From a pack the game keeps loaded, shared by other actor types: read only here.",
                false => "Read only until its pack is found: the packs are still being read.",
            });
            let _off = ui.begin_disabled_with_cond(true);
            match doc {
                Ok(doc) => drop(fields(ui, &mut doc.clone(), class)),
                Err(e) => ui.text_colored([1.0, 0.5, 0.4, 1.0], e.as_str()),
            }
            continue;
        }
        if edited && param_registry::not_shown(path) {
            ui.text_disabled("The game takes some of the changes to this file with the next load only: Save first.");
        }
        let changed = match document.as_mut().map(|d| &mut d.content) {
            Some(Ok(Content::Byml(doc))) => fields(ui, doc, class),
            Some(Ok(_)) => {
                ui.text_disabled("Shown in another form in Documents.");
                false
            }
            Some(Err(e)) => {
                ui.text_colored([1.0, 0.5, 0.4, 1.0], e.as_str());
                false
            }
            None => false,
        };
        if let Some(d) = document.filter(|_| changed) {
            d.touch();
        }
    }
}

/// The fields of a file, or of an object in it: those it sets and those its class has besides, which it sets once they are
/// changed. Whether one was changed.
fn fields(ui: &Ui, doc: &mut Byml, class: Option<&Fields>) -> bool {
    let Byml::Dict(d) = doc else {
        let to = field_widget(ui, "root", doc);
        return to.map(|v| *doc = v).is_some();
    };
    let without = with_unset(d, class);
    let mut changed = false;
    for (key, mut value, set) in without {
        let inner = class.and_then(|c| c.under(&key));
        let to = match (&mut value, inner) {
            (Byml::Dict(_), Some(inner)) => ui.tree_node(&key).is_some_and(|_open| fields(ui, &mut value, Some(inner))),
            (Byml::Array(a), Some(inner)) if inner.entries.len() == a.len() && !a.is_empty() => {
                ui.tree_node(format!("{key} [{}]###{key}", a.len())).is_some_and(|_open| entries(ui, a, inner))
            }
            _ => field_widget(ui, &key, &value).map(|v| value = v).is_some(),
        };
        if !set && ui.is_item_hovered() {
            ui.tooltip_text("Not set in this file: the value it has without.");
        }
        if to {
            d.insert(key, value);
            changed = true;
        }
    }
    changed
}

/// The entries of a list of objects.
fn entries(ui: &Ui, list: &mut [Byml], class: &Fields) -> bool {
    list.iter_mut().zip(&class.entries).enumerate().fold(false, |changed, (i, (entry, class))| {
        let _id = ui.push_id(i as i32);
        ui.tree_node(i.to_string()).is_some_and(|_open| fields(ui, entry, Some(class))) | changed
    })
}

/// Each field of a file by its name, its value and whether the file sets it.
fn with_unset(d: &std::collections::BTreeMap<String, Byml>, class: Option<&Fields>) -> Vec<(String, Byml, bool)> {
    let mut all: std::collections::BTreeMap<&str, (Byml, bool)> = std::collections::BTreeMap::new();
    if let Some(class) = class {
        all.extend(class.plain.iter().map(|(name, value)| (name.as_str(), (value.clone(), false))));
        let objects = class.inner.iter().filter(|(_, f)| !f.plain.is_empty() || !f.inner.is_empty());
        all.extend(objects.map(|(name, _)| (name.as_str(), (Byml::Dict(Default::default()), false))));
    }
    all.extend(d.iter().map(|(name, value)| (name.as_str(), (value.clone(), true))));
    all.into_iter().map(|(name, (value, set))| (name.to_string(), value, set)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_shows_the_fields_it_does_not_set() {
        let class = Fields { plain: vec![("A".into(), Byml::F32(1.0)), ("B".into(), Byml::F32(2.0))], ..Default::default() };
        let set = [("B".to_string(), Byml::F32(5.0)), ("$parent".to_string(), Byml::String("x".into()))].into();
        let all = with_unset(&set, Some(&class));
        assert_eq!(all, [("$parent".into(), Byml::String("x".into()), true), ("A".into(), Byml::F32(1.0), false), ("B".into(), Byml::F32(5.0), true)]);
    }
}
