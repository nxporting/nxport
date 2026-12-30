// The Actor window: an actor type's parameter files as its pack holds them, the actor's own (ActorParam) and each of its
// components', each with the files it takes values from ($parent), to edit. The files are the documents' (documents), as in
// the Documents window.

use std::sync::mpsc::Receiver;

use dear_imgui_rs::Ui;

use super::documents::{self, Content, Documents, Key};
use crate::horizon::fs::mod_writer::{ModBuilder, Project};
use crate::profile::engines::modulesystem::ares::param_registry;
use crate::profile::engines::modulesystem::engine::actor::actor_pack::ActorPack;
use crate::profile::engines::modulesystem::engine::physics::physics_params::Physics;
use crate::profile::libs::byaml::byml::Byml;
use crate::profile::libs::byaml::message::field_widget;

/// One parameter file.
enum ParamFile {
    /// In the actor type's pack: a document.
    Own(Key),
    /// Not in it (its path): in one of the packs the game keeps loaded, or nowhere. Shown, not edited.
    Resident(String, Result<Byml, String>),
}

/// What was read of an actor type's pack.
struct Params {
    name: String,
    pack: String,
    /// The actor's own file and the files it takes values from, nearest first.
    actor: Vec<ParamFile>,
    /// Each component (by its name in Components), the file that names it, and its file chain, nearest first.
    components: Vec<(String, String, Vec<ParamFile>)>,
    /// The bodies its Physics component makes, where it has one.
    physics: Option<Physics>,
    /// The pack's files among those.
    files: Vec<(Key, Vec<u8>)>,
}

#[derive(Default)]
pub struct Panel {
    /// The actor type the window shows.
    shown: Option<String>,
    asked: Option<Receiver<Result<Params, String>>>,
    params: Option<Result<Params, String>>,
}

impl Panel {
    /// Shows the actor type `name`.
    pub fn open(&mut self, name: &str, staged: &ModBuilder, project: Project) {
        if self.shown.as_deref() == Some(name) {
            return;
        }
        self.shown = Some(name.to_string());
        self.read_again(staged, project);
    }

    /// Reads the actor type shown again: its files may be others now.
    pub fn read_again(&mut self, staged: &ModBuilder, project: Project) {
        if let Some(name) = &self.shown {
            self.asked = Some(read(name.clone(), staged.clone(), project));
        }
    }

    pub fn draw(&mut self, ui: &Ui, docs: &mut Documents) {
        if let Some(mut got) = self.asked.as_ref().and_then(|a| a.try_recv().ok()) {
            docs.hold(got.as_mut().map_or_else(|_| Vec::new(), |p| std::mem::take(&mut p.files)));
            self.params = Some(got);
            self.asked = None;
        }
        if self.asked.is_some() {
            ui.text_disabled("Reading the actor's pack through the game...");
            return;
        }
        let Some(params) = &self.params else {
            ui.text_disabled("Click an actor type's name in Details, or pick one in Add actor.");
            return;
        };
        let p = match params {
            Ok(p) => p,
            Err(e) => {
                ui.text_colored([1.0, 0.5, 0.4, 1.0], e.as_str());
                return;
            }
        };
        let of_pack = |d: &&documents::Document| d.key.archive.as_deref() == Some(p.pack.as_str()) && d.changed();
        let unsaved = docs.open.iter().filter(of_pack).count();
        ui.text(&p.name);
        ui.text_disabled(&p.pack);
        if param_registry::ParamFile::can_read_again() {
            ui.text_disabled("The game gets changed values at once, for every actor that shares the file. Lists, files named by a file, and what an actor took when it was made come with the next load: Save first.");
        } else {
            ui.text_disabled("Not shown live: Save, and the game uses the changes when it loads this actor type again.");
        }
        if unsaved > 0 {
            ui.text_colored([1.0, 0.8, 0.3, 1.0], format!("{unsaved} changed: Save keeps them in the project's copy of the pack"));
        }
        ui.separator();
        ui.child_window("##actor_params").build(ui, || {
            if let Some(physics) = &p.physics {
                if let Some(_open) = ui.tree_node(format!("Physics ({} bodies)###physics", physics.count())) {
                    physics.draw(ui);
                }
            }
            if let Some(_open) = ui.tree_node_config("Actor").default_open(true).push() {
                chain(ui, &p.actor, docs);
            }
            if let Some(_open) = ui.tree_node_config(format!("Components ({})###components", p.components.len())).default_open(true).push() {
                for (name, from, files) in &p.components {
                    let _id = ui.push_id(name.as_str());
                    let open = ui.tree_node(name.as_str());
                    if ui.is_item_hovered() {
                        ui.tooltip_text(format!("Named in {from}"));
                    }
                    if open.is_some() {
                        chain(ui, files, docs);
                    }
                }
            }
        });
    }
}

/// A file and the files it takes values from: each a node with its fields.
fn chain(ui: &Ui, files: &[ParamFile], docs: &mut Documents) {
    for (i, f) in files.iter().enumerate() {
        let mut document = match f {
            ParamFile::Own(key) => docs.open.iter_mut().find(|d| d.key == *key),
            ParamFile::Resident(..) => None,
        };
        let path = match f {
            ParamFile::Own(key) => &key.path,
            ParamFile::Resident(path, _) => path,
        };
        let _id = ui.push_id(path.as_str());
        let edited = document.as_ref().is_some_and(|d| d.changed());
        let label = format!("{}{path}{}", if i == 0 { "" } else { "$parent: " }, if edited { " *" } else { "" });
        let Some(_open) = ui.tree_node_config(&label).default_open(i == 0).push() else { continue };
        let packs = crate::profile::engines::modulesystem::ares::pack_catalog::with(|c| c.files.get(path).map_or(0, Vec::len));
        if packs > 1 {
            let reading = if crate::profile::engines::modulesystem::ares::pack_catalog::complete() { "" } else { " so far" };
            ui.text_disabled(format!("In {packs} packs{reading}"));
            if ui.is_item_hovered() {
                ui.tooltip_text("Other actor types' packs hold this file too. Save changes the copy in this actor type's pack.");
            }
        }
        if let ParamFile::Resident(_, doc) = f {
            ui.text_disabled("From a pack the game keeps loaded, shared by other actor types: read only here.");
            let _off = ui.begin_disabled_with_cond(true);
            match doc {
                Ok(doc) => drop(fields(ui, &mut doc.clone())),
                Err(e) => ui.text_colored([1.0, 0.5, 0.4, 1.0], e.as_str()),
            }
            continue;
        }
        if edited && param_registry::not_shown(path) {
            ui.text_disabled("The game takes changes to this file with the next load only: Save first.");
        }
        let changed = match document.as_mut().map(|d| &mut d.content) {
            Some(Ok(Content::Byml(doc))) => fields(ui, doc),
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

/// A file's fields. Whether one was changed.
fn fields(ui: &Ui, doc: &mut Byml) -> bool {
    let Byml::Dict(d) = doc else {
        let to = field_widget(ui, "root", doc);
        return to.map(|v| *doc = v).is_some();
    };
    let to: Vec<(String, Byml)> = d.iter().filter_map(|(k, v)| Some((k.clone(), field_widget(ui, k, v)?))).collect();
    let changed = !to.is_empty();
    d.extend(to);
    changed
}

/// Reads the actor type's parameter files on the game's thread.
fn read(name: String, staged: ModBuilder, project: Project) -> Receiver<Result<Params, String>> {
    let (done, answer) = std::sync::mpsc::channel();
    crate::profile::game_thread::post(move || {
        let _ = done.send(params(&name, &staged, &project));
    });
    answer
}

fn params(name: &str, staged: &ModBuilder, project: &Project) -> Result<Params, String> {
    let pack = ActorPack::open(name).ok_or_else(|| format!("{name}: the game has no pack for this actor type."))?;
    let archive = format!("Pack/Actor/{name}.pack");
    let mut own = Vec::new();
    let mut files = |reference: &str| files(&pack, &archive, reference, &mut own);
    let actor = files(&pack.actor());
    // The game keeps no table of an actor's components, only each file's; a component named nearer the actor takes the
    // place of one of the same name further up.
    let mut components: Vec<(String, String, Vec<ParamFile>)> = Vec::new();
    for f in &actor {
        let path = match f {
            ParamFile::Own(key) => &key.path,
            ParamFile::Resident(path, _) => path,
        };
        let Some(Byml::Dict(named)) = pack.any_doc(path).and_then(|d| d.get("Components").cloned()) else { continue };
        for (component, reference) in named {
            let Byml::String(reference) = reference else { continue };
            if !components.iter().any(|(c, _, _)| *c == component) {
                let chain = files(&reference);
                components.push((component, path.clone(), chain));
            }
        }
    }
    // The first Physics component along the actor's files, as above.
    let physics = pack.inherited(&pack.actor(), &|d| d.get("Components")?.get("PhysicsRef").cloned());
    let physics = physics.as_ref().and_then(Byml::as_str).and_then(|r| Physics::read(&pack, r));
    // Each as an edit starts from it.
    let files = documents::load_all(staged, project, &archive, &own)?;
    Ok(Params { name: name.to_string(), pack: archive, actor, components, physics, files })
}

/// The file `reference` names and the files it takes values from; the paths of the pack's are added to `own`.
fn files(pack: &ActorPack, archive: &str, reference: &str, own: &mut Vec<String>) -> Vec<ParamFile> {
    pack.chain(reference)
        .into_iter()
        .map(|path| {
            if pack.doc(&path).is_none() {
                let doc = ActorPack::resident_doc(&path).ok_or_else(|| "Not a parameter file in the pack or in a loaded one.".to_string());
                return ParamFile::Resident(path, doc);
            }
            if !own.contains(&path) {
                own.push(path.clone());
            }
            ParamFile::Own(Key { archive: Some(archive.to_string()), path })
        })
        .collect()
}
