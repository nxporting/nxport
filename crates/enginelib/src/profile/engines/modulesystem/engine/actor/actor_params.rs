// The Actor window: an actor type's parameter files as its pack holds them, the actor's own
// (ActorParam) and each of its components', each with the files it takes values from ($parent), editable; Save writes
// the changed files into that pack in the project.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::Receiver;
use std::sync::Mutex;

use dear_imgui_rs::Ui;

use crate::profile::engines::modulesystem::ares::param_registry;

use crate::profile::engines::modulesystem::engine::actor::actor_pack::ActorPack;
use crate::profile::libs::byaml::byml::Byml;
use crate::profile::engines::modulesystem::engine::physics::physics_params::Physics;
use crate::profile::engines::modulesystem::editor::ui::widgets::field_widget;

/// The changed files the game did not take at once: it has none of that name loaded, or its class reads itself.
static NOT_LIVE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// One parameter file of the pack.
pub struct ParamFile {
    pub path: String,
    pub doc: Result<Byml, String>,
    pub edited: bool,
    /// Not in the actor type's pack (one of the packs the game keeps loaded): shown, not saved with the pack.
    pub resident: bool,
}

impl ParamFile {
    /// Has the game read the file's values as they are now into its own copy of the file.
    fn apply(&self) {
        let Ok(doc) = &self.doc else { return };
        if !param_registry::ParamFile::can_read_again() {
            return;
        }
        let (reference, doc) = (format!("?{}", self.path), crate::profile::libs::byaml::byml::write(doc));
        crate::profile::game_thread::post(move || {
            let live = param_registry::ParamFile::open(&reference).is_some_and(|f| f.read_again(doc));
            let mut not_live = NOT_LIVE.lock().unwrap();
            if live {
                not_live.remove(&reference[1..]);
            } else {
                not_live.insert(reference[1..].to_string());
            }
        });
    }
}

/// What was read of an actor type's pack.
pub struct Params {
    pub name: String,
    pub pack: String,
    /// The actor's own file and the files it takes values from, nearest first.
    pub actor: Vec<ParamFile>,
    /// Each component (by its name in Components), the file that names it, and its file chain, nearest first.
    pub components: Vec<(String, String, Vec<ParamFile>)>,
    /// The bodies its Physics component makes, where it has one.
    pub physics: Option<Physics>,
}

impl Params {
    /// The files with unsaved changes.
    fn edited(&self) -> impl Iterator<Item = &ParamFile> {
        self.actor.iter().chain(self.components.iter().flat_map(|(_, _, f)| f.iter())).filter(|f| f.edited)
    }
}

#[derive(Default)]
pub struct Panel {
    /// The actor type the window shows.
    shown: Option<String>,
    asked: Option<Receiver<Result<Params, String>>>,
    params: Option<Result<Params, String>>,
    /// The other actor types with unsaved changes, by their pack.
    kept: BTreeMap<String, Params>,
}

impl Panel {
    /// The changed files: (pack, file path, what it holds now), for Save.
    pub fn changed(&self) -> Vec<(String, String, Byml)> {
        let shown = self.params.iter().flatten();
        let of = |p: &Params| p.edited().filter_map(|f| Some((p.pack.clone(), f.path.clone(), f.doc.as_ref().ok()?.clone()))).collect::<Vec<_>>();
        shown.chain(self.kept.values()).flat_map(of).collect()
    }

    /// `written` (as changed() gave it) is in the project. What was changed since stays to be saved.
    pub fn saved(&mut self, written: &[(String, String, Byml)]) {
        for p in self.params.iter_mut().flatten().chain(self.kept.values_mut()) {
            let files = p.actor.iter_mut().chain(p.components.iter_mut().flat_map(|(_, _, f)| f.iter_mut()));
            for f in files.filter(|f| f.edited) {
                let now = f.doc.as_ref().ok();
                f.edited = !written.iter().any(|(pack, path, doc)| *pack == p.pack && *path == f.path && Some(doc) == now);
            }
        }
        self.kept.retain(|_, p| p.edited().next().is_some());
    }

    /// Shows the actor type `name`; the unsaved changes to the one shown before are kept.
    pub fn open(&mut self, name: &str) {
        if self.shown.as_deref() == Some(name) {
            return;
        }
        self.shown = Some(name.to_string());
        if let Some(Ok(p)) = self.params.take().filter(|p| p.as_ref().is_ok_and(|p| p.edited().next().is_some())) {
            self.kept.insert(p.pack.clone(), p);
        }
        self.asked = Some(read(name.to_string()));
    }

    pub fn draw(&mut self, ui: &Ui) {
        if let Some(got) = self.asked.as_ref().and_then(|a| a.try_recv().ok()) {
            self.params = Some(got.map(|p| self.kept.remove(&p.pack).unwrap_or(p)));
            self.asked = None;
        }
        if self.asked.is_some() {
            ui.text_disabled("Reading the actor's pack through the game...");
            return;
        }
        let Some(params) = &mut self.params else {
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
        let unsaved = p.edited().count();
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
                chain(ui, &mut p.actor);
            }
            if let Some(_open) = ui.tree_node_config(format!("Components ({})###components", p.components.len())).default_open(true).push() {
                for (name, from, files) in &mut p.components {
                    let _id = ui.push_id(name.as_str());
                    let open = ui.tree_node(name.as_str());
                    if ui.is_item_hovered() {
                        ui.tooltip_text(format!("Named in {from}"));
                    }
                    if open.is_some() {
                        chain(ui, files);
                    }
                }
            }
        });
    }
}

/// A file and the files it takes values from: each a node with its fields.
fn chain(ui: &Ui, files: &mut [ParamFile]) {
    for (i, f) in files.iter_mut().enumerate() {
        let _id = ui.push_id(f.path.as_str());
        let label = format!("{}{}{}", if i == 0 { "" } else { "$parent: " }, f.path, if f.edited { " *" } else { "" });
        let Some(_open) = ui.tree_node_config(&label).default_open(i == 0).push() else { continue };
        let packs = crate::profile::engines::modulesystem::ares::pack_catalog::with(|c| c.files.get(&f.path).map_or(0, Vec::len));
        if packs > 1 {
            let reading = if crate::profile::engines::modulesystem::ares::pack_catalog::complete() { "" } else { " so far" };
            ui.text_disabled(format!("In {packs} packs{reading}"));
            if ui.is_item_hovered() {
                ui.tooltip_text("Other actor types' packs hold this file too. Save changes the copy in this actor type's pack.");
            }
        }
        if f.resident {
            ui.text_disabled("From a pack the game keeps loaded, shared by other actor types: read only here.");
        }
        if f.edited && NOT_LIVE.lock().unwrap().contains(&f.path) {
            ui.text_disabled("The game takes changes to this file with the next load only: Save first.");
        }
        let _off = ui.begin_disabled_with_cond(f.resident);
        let mut changed = false;
        match &mut f.doc {
            Err(e) => ui.text_colored([1.0, 0.5, 0.4, 1.0], e.as_str()),
            Ok(Byml::Dict(d)) => {
                let mut to = Vec::new();
                for (k, v) in d.iter() {
                    if let Some(v) = field_widget(ui, k, v) {
                        to.push((k.clone(), v));
                    }
                }
                changed = !to.is_empty();
                d.extend(to);
            }
            Ok(other) => {
                if let Some(v) = field_widget(ui, "root", other) {
                    *other = v;
                    changed = true;
                }
            }
        }
        if changed {
            f.edited = true;
            f.apply();
        }
    }
}

/// Reads the actor type's parameter files on the game's thread.
fn read(name: String) -> Receiver<Result<Params, String>> {
    let (done, answer) = std::sync::mpsc::channel();
    crate::profile::game_thread::post(move || {
        let _ = done.send(params(&name));
    });
    answer
}

fn params(name: &str) -> Result<Params, String> {
    let pack = ActorPack::open(name).ok_or_else(|| format!("{name}: the game has no pack for this actor type."))?;
    let actor = files(&pack, &pack.actor());
    // The game keeps no table of an actor's components, only each file's; a component named nearer the actor takes the
    // place of one of the same name further up.
    let mut components: Vec<(String, String, Vec<ParamFile>)> = Vec::new();
    for f in &actor {
        let Ok(d) = &f.doc else { continue };
        let Some(Byml::Dict(named)) = d.get("Components") else { continue };
        for (component, reference) in named {
            let Byml::String(reference) = reference else { continue };
            if !components.iter().any(|(c, _, _)| c == component) {
                components.push((component.clone(), f.path.clone(), files(&pack, reference)));
            }
        }
    }
    // The first Physics component along the actor's files, as above.
    let reference = actor.iter().find_map(|f| f.doc.as_ref().ok()?.get("Components")?.get("PhysicsRef")?.as_str().map(str::to_string));
    let physics = reference.and_then(|r| Physics::read(&pack, &r));
    Ok(Params { name: name.to_string(), pack: format!("Pack/Actor/{name}.pack"), actor, components, physics })
}

/// The file `reference` names and the files it takes values from.
fn files(pack: &ActorPack, reference: &str) -> Vec<ParamFile> {
    pack.chain(reference)
        .into_iter()
        .map(|path| {
            let own = pack.doc(&path);
            let resident = own.is_none();
            let doc = own.or_else(|| ActorPack::resident_doc(&path)).ok_or_else(|| "Not a parameter file in the pack or in a loaded one.".to_string());
            ParamFile { path, doc, edited: false, resident }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pack: &str, value: i32) -> Params {
        let file = ParamFile { path: "a".to_string(), doc: Ok(Byml::I32(value)), edited: true, resident: false };
        Params { name: pack.to_string(), pack: pack.to_string(), actor: vec![file], components: Vec::new(), physics: None }
    }

    #[test]
    fn only_what_was_written_is_saved() {
        let mut panel = Panel { params: Some(Ok(params("shown", 1))), ..Default::default() };
        panel.kept.insert("written".to_string(), params("written", 1));
        panel.kept.insert("later".to_string(), params("later", 1));
        let written = panel.changed();
        assert_eq!(written.len(), 3);
        panel.kept.get_mut("later").unwrap().actor[0].doc = Ok(Byml::I32(2));
        panel.saved(&written);
        assert_eq!(panel.changed(), vec![("later".to_string(), "a".to_string(), Byml::I32(2))]);
    }
}
