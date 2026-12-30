// The Details window: the selected entry of a Banc file, to copy, remove, and edit what the file holds of it: its place, its
// fields, its links and rails and its logic groups; or the selected rail's points. Its actor type is a file of its own: its
// name opens it in the Actor window.

mod entry_links;
mod entry_rails;

use crate::profile::libs::sead::math::transform;
use dear_imgui_rs::Ui;

use crate::profile::libs::byaml::byml::Byml;
use super::document::{Document, Parameters};
use crate::profile::engines::modulesystem::engine::banc::links::{self, Kind};
use crate::profile::engines::modulesystem::engine::banc::rails;
use crate::profile::libs::byaml::message::field_widget;
use crate::horizon::fs::mod_writer::Project;
use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
use crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor;
use self::entry_links::*;
use self::entry_rails::*;

/// What the window keeps between frames: the link and the rail reference being made, and the search of the entries and
/// rails they can name.
#[derive(Default)]
pub struct Panel {
    new_kind: Option<Kind>,
    new_dst: Option<u64>,
    new_rail_kind: Option<Kind>,
    new_rail: Option<u64>,
    search: String,
    /// The actor type whose name was clicked, for the Actor window to open.
    pub open_type: Option<String>,
}

/// An actor type's name, which opens it.
fn type_link(ui: &Ui, name: &str) -> bool {
    let clicked = ui.text_link(name);
    if ui.is_item_hovered() {
        ui.tooltip_text("Open this actor type in the Actor window");
    }
    clicked
}

/// Returns the object it selected, if it selected one (a link's entry, an entry naming a rail).
pub fn draw(ui: &Ui, panel: &mut Panel, doc: &mut Document, project: &Project) -> Option<u64> {
    if doc.selected_rail().is_some() {
        return rail(ui, doc, project);
    }
    if let Some(actor) = doc.runtime() {
        let mut go = None;
        match Actor(actor).name() {
            Some(name) => {
                if type_link(ui, &name) {
                    panel.open_type = Some(name);
                }
            }
            None => ui.text("Actor"),
        }
        runtime(ui, actor);
        go = components(ui, actor).or(go);
        ui.separator();
        ai_graph_button(ui);
        if let Some(go) = go {
            doc.select_runtime(go);
        }
        return None;
    }
    let Some((hash, item)) = doc.selected() else {
        ui.text_disabled("Click something in the game, or pick it in the Outliner.");
        return None;
    };
    let id = item.id;
    let actor = super::objects::placed_actor(id).filter(|a| a.hash == hash);
    let new = !item.exists_saved;
    ui.text("Gyaml");
    ui.same_line();
    let gyaml = item.new_type().map(str::to_string).or_else(|| doc.entry_label(hash)).unwrap_or_else(|| item.label.clone());
    if type_link(ui, &gyaml) {
        panel.open_type = Some(gyaml);
    }
    ui.text_disabled(format!("Banc  {}", item.entry.as_ref().map_or("not found", |e| e.file.as_str())));
    if ui.is_item_hovered() {
        ui.tooltip_text(format!("Hash {hash:#018x}"));
    }
    if !item.exists_now {
        ui.text_disabled(if item.exists_saved { "Removed: Save takes it out of its Banc file." } else { "Removed." });
        return None;
    }
    match &actor {
        None if new => ui.text_disabled("New: Save adds it to its Banc file. It is not in the world now."),
        _ if new => ui.text_disabled("New: Save adds it to its Banc file."),
        None => ui.text_disabled("Its Banc file is not loaded now: changes show when it is."),
        Some(a) if !a.spawned => ui.text_disabled("Not spawned now: changes show when it spawns."),
        _ => {}
    }
    if ui.button("Duplicate") {
        doc.duplicate(hash);
        return None;
    }
    ui.same_line();
    if ui.button("Delete") {
        doc.remove(hash);
        return None;
    }
    let spawned = PreActor(id).actor().filter(|_| actor.as_ref().is_some_and(|a| a.spawned));
    let mut selected = None;
    let Some(_tabs) = ui.tab_bar("details") else { return None };
    if let Some(_tab) = ui.tab_item("Placement") {
        placement(ui, doc, hash);
    }
    if let Some(_tab) = ui.tab_item("Properties") {
        fields(ui, doc, hash);
    }
    if let Some(_tab) = ui.tab_item("Links") {
        selected = links_section(ui, panel, doc, hash, project);
        ui.separator();
        rails_section(ui, panel, doc, hash);
    }
    if let Some(_tab) = ui.tab_item("Logic") {
        match spawned {
            Some(_) => ai_graph_button(ui),
            None => ui.text_disabled("Its AI graph can be opened while it is spawned."),
        }
        ui.separator();
        selected = logic_section(ui, doc, hash).and_then(|h| doc.select_entry(h, project)).or(selected);
    }
    selected
}

/// Where the entry is: in the world, or in its Banc file while that was never loaded.
fn placement(ui: &Ui, doc: &mut Document, hash: u64) {
    let Some((_, item)) = doc.selected() else { return };
    let (mut t, original) = (item.now, item.original);
    let _width = ui.push_item_width(-90.0);
    let mut degrees = t.rotation.map(f32::to_degrees);
    let mut changed = ui.drag_config("Translate").speed(0.05).build_array(ui, &mut t.position);
    if ui.drag_config("Rotate").speed(0.5).build_array(ui, &mut degrees) {
        t.rotation = degrees.map(f32::to_radians);
        changed = true;
    }
    changed |= ui.drag_config("Scale").speed(0.01).range(0.01, 100.0).build_array(ui, &mut t.scale);
    t.scale = t.scale.map(|s| s.max(0.01));
    if changed {
        doc.set(hash, t, true);
    }
    let _off = ui.begin_disabled_with_cond(t == original);
    if ui.button("Revert") {
        doc.set(hash, original, false);
    }
}

/// The entry's own fields, to edit.
fn fields(ui: &Ui, doc: &mut Document, hash: u64) {
    let Some((_, item)) = doc.selected() else { return };
    let mut edited = None;
    match &item.parameters {
        Parameters::Reading => ui.text_disabled("Reading its Banc file..."),
        Parameters::Unknown(why) => ui.text_disabled(format!("Parameters: {why}")),
        Parameters::Read { now, .. } if now.is_empty() => ui.text_disabled("No fields of its own."),
        Parameters::Read { now, .. } => {
            ui.text_disabled("Fields (take effect when the area is loaded again)");
            let _width = ui.push_item_width(-160.0);
            for (name, value) in now.iter().filter(|(n, _)| n.as_str() != links::FIELD && n.as_str() != rails::FIELD) {
                if let Some(to) = field_widget(ui, name, value) {
                    edited = Some((name.clone(), to));
                }
            }
        }
    }
    if let Some((name, to)) = edited {
        doc.set_parameter(hash, &name, to);
    }
}

/// Opens the graph the selected actor runs.
fn ai_graph_button(ui: &Ui) {
    if ui.button("Open AI graph") {
        crate::host::workspace::show(crate::profile::engines::modulesystem::engine::ai::ai_graph::WINDOW);
    }
}

/// The map logic the entry takes part in: each group's graphs, and its members, which a click selects.
fn logic_section(ui: &Ui, doc: &Document, hash: u64) -> Option<u64> {
    let mut go = None;
    let groups = doc.logic_groups(hash);
    if groups.is_empty() {
        ui.text_disabled("In no AiGroups of the Banc files read.");
    } else {
        ui.text_disabled(format!("AiGroups ({})", groups.len()));
        for (i, group) in groups.into_iter().enumerate() {
            let graphs = links::group_graphs(group);
            let file_name = |g: &str| g.rsplit('/').next().unwrap_or(g).split('.').next().unwrap_or(g).to_string();
            let title = graphs.iter().map(|g| file_name(g)).collect::<Vec<_>>().join(", ");
            let open = ui.tree_node(format!("{title}###group{i}"));
            if ui.is_item_hovered() {
                ui.tooltip_text(graphs.join("\n"));
            }
            if let Some(_open) = open {
                for graph in &graphs {
                    if ui.small_button(format!("Open graph###graph{graph}")) {
                        crate::profile::engines::modulesystem::engine::ai::ai_graph::open(graph);
                    }
                    if ui.is_item_hovered() {
                        ui.tooltip_text(graph);
                    }
                }
                for (j, (member, called)) in links::group_members(group).into_iter().enumerate() {
                    let what = doc.entry_label(member).unwrap_or_else(|| "in a map file not read".to_string());
                    let called = if called.is_empty() { String::new() } else { format!("{called}: ") };
                    if ui.selectable_config(format!("{called}{what}###member{j}")).selected(member == hash).build() {
                        go = Some(member);
                    }
                }
            }
        }
    }
    go
}

/// Where an actor the game spawned at run time is, to look at (it has no map entry to edit).
fn runtime(ui: &Ui, actor: u64) {
    let placed = crate::profile::engines::modulesystem::engine::actor::runtime_placement::runtime_placed(actor);
    let _wrap = ui.push_text_wrap_pos(0.0);
    ui.text_disabled(match placed {
        Some(p) if p.set_by_game => "Spawned by the game, and placed anew by it every frame (worn, carried, ...): move what it follows.",
        Some(_) => "Spawned by the game: not in a map file. It can be moved while the game runs; that is not saved.",
        None => "Spawned by the game: not in a map file, and not made from a placement, so it can be looked at, not edited.",
    });
    match Actor(actor).position() {
        Some([x, y, z]) => ui.text_disabled(format!("Position  {x:.2}, {y:.2}, {z:.2}")),
        None => ui.text_disabled("Position  unknown"),
    }
}

/// The actor's components the editor knows, with their fields (shown, not edited yet), and the actors whose components
/// hold it or are held by it (a phone whose ModelBind names its owner); a click on one the game spawned selects it.
fn components(ui: &Ui, actor: u64) -> Option<u64> {
    use crate::profile::engines::modulesystem::engine::component::component_view::Value;
    crate::profile::engines::modulesystem::engine::model::model_panel::section(ui, actor);
    let names = crate::profile::engines::modulesystem::engine::component::component_view::names(actor);
    if !names.is_empty() {
        ui.separator();
        if let Some(_open) = ui.tree_node(format!("Components ({})###components", names.len())) {
            for (slot, name) in &names {
                ui.text(name);
                if ui.is_item_hovered() {
                    ui.tooltip_text(format!("slot {slot}"));
                }
            }
        }
    }
    for view in crate::profile::engines::modulesystem::engine::component::component_view::views(actor) {
        ui.separator();
        ui.text(view.component);
        for f in &view.fields {
            let value = match &f.value {
                Value::Int(v) => v.to_string(),
                Value::Ints(v) => v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", "),
                Value::Bool(v) => v.to_string(),
                Value::Text(t) if t.is_empty() => "-".to_string(),
                Value::Text(t) => t.clone(),
                Value::Choice(k, names) => names.get(*k).copied().unwrap_or("?").to_string(),
                Value::Actor(None) => "none".to_string(),
                Value::Actor(Some(a)) => Actor(*a).name().unwrap_or_else(|| format!("{a:#x}")),
                Value::Matrix(m) => format!("t {:.2}, {:.2}, {:.2}", m[3], m[7], m[11]),
            };
            ui.text_disabled(format!("{}  {value}", f.name));
            if let (Err(why), true) = (&f.edit, ui.is_item_hovered()) {
                ui.tooltip_text(why);
            }
        }
    }
    let bound = crate::profile::engines::modulesystem::engine::component::component_view::bound_to(actor);
    if bound.is_empty() {
        return None;
    }
    ui.separator();
    ui.text(format!("Bound here ({})", bound.len()));
    let mut go = None;
    for (i, (other, component)) in bound.iter().enumerate() {
        let name = Actor(*other).name().unwrap_or_else(|| format!("{other:#x}"));
        if ui.selectable(format!("{name}  ({component})###bound{i}")) {
            go = Some(*other);
        }
    }
    go
}
