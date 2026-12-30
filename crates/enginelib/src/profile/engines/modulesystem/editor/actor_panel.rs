// The Details window: the selected entry of a Banc file, to copy, remove, and edit what the file holds of it: its place, its
// fields, its links and rails and its logic groups; or the selected rail's points. Its actor type is a file of its own: its
// name opens it in the Actor window.

use crate::profile::libs::sead::transform;
use dear_imgui_rs::Ui;

use crate::profile::libs::byaml::byml::Byml;
use super::document::{Document, Parameters};
use crate::profile::engines::modulesystem::engine::banc::links::{self, Kind};
use crate::profile::engines::modulesystem::engine::banc::rails;
use crate::profile::libs::byaml::message::field_widget;
use crate::horizon::fs::mod_writer::Project;
use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
use crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor;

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
    let actor = super::with(|b| b.placed_actor(id)).flatten().filter(|a| a.hash == hash);
    let new = !item.exists_saved;
    ui.text("Gyaml");
    ui.same_line();
    let gyaml = item.new_type.clone().or_else(|| doc.entry_label(hash)).unwrap_or_else(|| item.label.clone());
    if type_link(ui, &gyaml) {
        panel.open_type = Some(gyaml);
    }
    ui.text_disabled(format!("Banc  {}", item.entry.as_ref().map_or("not found", |e| e.file.as_str())));
    if ui.is_item_hovered() {
        ui.tooltip_text(format!("Hash {hash:#018x}"));
    }
    if !item.exists_now {
        ui.text_disabled("Removed: Save takes it out of its Banc file.");
        return None;
    }
    match &actor {
        None if new => ui.text_disabled("New: Save adds it to its Banc file. It is not in the world now."),
        _ if new => ui.text_disabled("New: Save adds it to its Banc file."),
        None => ui.text_disabled("Its Banc file is not loaded now."),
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
        placement(ui, doc, hash, actor.is_some() || new);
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

/// Where the entry is, to edit where it can be.
fn placement(ui: &Ui, doc: &mut Document, hash: u64, editable: bool) {
    let Some((_, item)) = doc.selected() else { return };
    let (mut t, original) = (item.now, item.original);
    let _off = ui.begin_disabled_with_cond(!editable);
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
        Parameters::Reading(_) => ui.text_disabled("Reading its Banc file..."),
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

/// The entry's links and the links to it from its map file: each by its kind and the entry at its other end, which a
/// click selects. The entry's own links can be named another kind, made to name another entry, removed and added.
fn links_section(ui: &Ui, panel: &mut Panel, doc: &mut Document, hash: u64, project: &Project) -> Option<u64> {
    let file = doc.selected().and_then(|(_, i)| i.entry.as_ref()).map(|e| e.file.clone());
    let Some(file) = file else { return None };
    let Some(mine) = doc.links(hash) else {
        ui.text_disabled("Links: once its Banc file is read.");
        return None;
    };
    let entries = doc.entries(&file);
    let kinds = doc.link_kinds();
    let named = |h: u64| entries.iter().find(|e| e.0 == h).map_or_else(|| "not in its map file".to_string(), |e| e.1.clone());
    if let Err(why) = doc.area(&file) {
        ui.text_disabled(format!("Its Banc file's Actors: {why}"));
    }
    let mut go = None;
    let mut changed = None;
    ui.text_disabled(format!("Links ({}, take effect when the area is loaded again)", mine.len()));
    for (i, link) in mine.iter().enumerate() {
        let _id = ui.push_id(i as i32);
        let dst = links::dst(link);
        let kind = links::kind(link);
        let to = dst.map_or_else(|| "?".to_string(), |d| format!("{}  {d:#018x}", named(d)));
        let open = ui.tree_node(format!("{} -> {to}###link", links::kind_label(&kind)));
        if let Some(_open) = open {
            if let Some(k) = kind_combo(ui, "Kind", &kinds, Some(&kind)) {
                changed = Some((i, Some(links::with_kind(link, &k))));
            }
            if let Some(d) = entry_combo(ui, "Entry", &entries, dst, &mut panel.search) {
                changed = Some((i, Some(links::with_dst(link, d))));
            }
            if ui.button("Select entry") {
                go = dst;
            }
            ui.same_line();
            if ui.button("Remove link") {
                changed = Some((i, None));
            }
        }
    }
    // A link to make: its kind and the entry it names.
    if let Some(_node) = ui.tree_node("Add link") {
        if let Some(k) = kind_combo(ui, "Kind", &kinds, panel.new_kind.as_ref()) {
            panel.new_kind = Some(k);
        }
        if let Some(d) = entry_combo(ui, "Entry", &entries, panel.new_dst, &mut panel.search) {
            panel.new_dst = Some(d);
        }
        let ready = panel.new_kind.is_some() && panel.new_dst.is_some();
        let _off = ui.begin_disabled_with_cond(!ready);
        if ui.button("Add") {
            if let (Some(kind), Some(dst)) = (&panel.new_kind, panel.new_dst) {
                let mut now = mine.clone();
                now.push(links::record(hash, dst, kind));
                doc.set_links(hash, now);
            }
        }
    }
    if let Some((i, to)) = changed {
        let mut now: Vec<Byml> = mine.clone();
        match to {
            Some(link) => now[i] = link,
            None => {
                now.remove(i);
            }
        }
        doc.set_links(hash, now);
    }
    let incoming = doc.incoming(hash);
    if !incoming.is_empty() {
        ui.text_disabled(format!("Linked from ({})", incoming.len()));
        for (i, (from, link)) in incoming.iter().enumerate() {
            let label = format!("{} <- {}  {from:#018x}###from{i}", links::kind_label(&links::kind(link)), named(*from));
            if ui.selectable(label) {
                go = Some(*from);
            }
        }
    }
    go.and_then(|h| doc.select_entry(h, project))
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

/// The rails the entry names, each by the kind of reference and the rail, which a click selects. They can be named another
/// kind, made to name another rail of the map file, removed and added.
fn rails_section(ui: &Ui, panel: &mut Panel, doc: &mut Document, hash: u64) {
    let file = doc.selected().and_then(|(_, i)| i.entry.as_ref()).map(|e| e.file.clone());
    let Some(file) = file else { return };
    let Some(mine) = doc.rail_records(hash) else {
        ui.text_disabled("Rails: once its Banc file is read.");
        return;
    };
    let all: Vec<(u64, String)> = doc.rails(&file).unwrap_or_default().iter().filter_map(|r| Some((rails::hash(r)?, rail_label(r)))).collect();
    let kinds = doc.rail_kinds();
    let named = |h: u64| all.iter().find(|r| r.0 == h).map_or_else(|| "not in its map file".to_string(), |r| r.1.clone());
    let mut go = None;
    let mut changed = None;
    let _scope = ui.push_id("rails");
    ui.text_disabled(format!("Rails ({}, take effect when the area is loaded again)", mine.len()));
    for (i, record) in mine.iter().enumerate() {
        let _id = ui.push_id(i as i32);
        let dst = links::dst(record);
        let kind = links::kind(record);
        let to = dst.map_or_else(|| "?".to_string(), |d| format!("{}  {d:#018x}", named(d)));
        if let Some(_open) = ui.tree_node(format!("{} -> {to}###rail", links::kind_label(&kind))) {
            if let Some(k) = kind_combo(ui, "Kind", &kinds, Some(&kind)) {
                changed = Some((i, Some(links::with_kind(record, &k))));
            }
            if let Some(d) = entry_combo(ui, "Rail", &all, dst, &mut panel.search) {
                changed = Some((i, Some(links::with_dst(record, d))));
            }
            if ui.button("Select rail") {
                go = dst;
            }
            ui.same_line();
            if ui.button("Remove") {
                changed = Some((i, None));
            }
        }
    }
    if let Some(_node) = ui.tree_node("Add rail") {
        if let Some(k) = kind_combo(ui, "Kind", &kinds, panel.new_rail_kind.as_ref()) {
            panel.new_rail_kind = Some(k);
        }
        if let Some(d) = entry_combo(ui, "Rail", &all, panel.new_rail, &mut panel.search) {
            panel.new_rail = Some(d);
        }
        let ready = panel.new_rail_kind.is_some() && panel.new_rail.is_some();
        let _off = ui.begin_disabled_with_cond(!ready);
        if ui.button("Add") {
            if let (Some(kind), Some(dst)) = (&panel.new_rail_kind, panel.new_rail) {
                let mut now = mine.clone();
                now.push(rails::record(dst, kind));
                doc.set_rail_records(hash, now);
            }
        }
    }
    if let Some((i, to)) = changed {
        let mut now = mine.clone();
        match to {
            Some(record) => now[i] = record,
            None => {
                now.remove(i);
            }
        }
        doc.set_rail_records(hash, now);
    }
    if let Some(rail) = go {
        doc.select_rail(&file, rail, None);
    }
}

/// How a rail reads: its kind (its record's class and name, as a link's) and how many points it has.
fn rail_label(rail: &Byml) -> String {
    format!("{}  {} points", links::kind_label(&links::kind(rail)), rails::points(rail).len())
}

/// The selected rail: its points, which a click selects (the selected one is moved with the handles, copied and removed),
/// and the entries of its map file that name it, which a click selects.
fn rail(ui: &Ui, doc: &mut Document, project: &Project) -> Option<u64> {
    let sel = doc.selected_rail()?.clone();
    let Some(rail) = doc.rail(&sel.file, sel.hash).cloned() else {
        ui.text_disabled("The rail is not in its Banc file now.");
        return None;
    };
    let placed = doc.placement(&sel.file);
    ui.text(format!("Rail  {}", links::kind_label(&links::kind(&rail))));
    ui.text_disabled(format!("Banc  {}", sel.file));
    ui.text_disabled(format!("Hash  {:#018x}  {}", sel.hash, if rails::closed(&rail) { "closed" } else { "open" }));
    ui.separator();
    let points = rails::points(&rail);
    ui.text_disabled(format!("Points ({}; moved points and handles apply at once, added or removed ones when the area is loaded again)", points.len()));
    let mut picked = None;
    for (i, p) in points.iter().enumerate() {
        let at = rails::position(p).map(|p| transform::placed_at(&placed, p));
        let text = at.map_or_else(|| "?".to_string(), |[x, y, z]| format!("{x:.2}, {y:.2}, {z:.2}"));
        if ui.selectable_config(format!("{i}  {text}###point{i}")).selected(sel.point == Some(i)).build() {
            picked = Some(i);
        }
    }
    if let Some(i) = picked {
        doc.select_rail(&sel.file, sel.hash, Some(i));
    }
    if let Some(i) = sel.point.filter(|&i| i < points.len()) {
        let has_handle = rails::handle(&points[i]).is_some();
        if has_handle {
            ui.text_disabled("Click a handle end in the world to move it; the other end mirrors it.");
            if ui.button("Remove handle") {
                doc.set_point_handle(false);
            }
        } else if ui.button("Add handle") {
            doc.set_point_handle(true);
        }
    }
    if let Some(mut at) = doc.selected_point() {
        let _width = ui.push_item_width(-90.0);
        let label = match doc.rail_handle() {
            None => "Translate",
            Some(super::document::HandleEnd::Out) => "Control1",
            Some(super::document::HandleEnd::Back) => "Control1 mirrored",
        };
        if ui.drag_config(label).speed(0.05).build_array(ui, &mut at) {
            doc.move_point(at, true);
        }
        if ui.button("Duplicate point") {
            doc.add_point();
        }
        ui.same_line();
        if ui.button("Remove point") {
            doc.remove_point();
        }
    }
    let users = doc.rail_users(&sel.file, sel.hash);
    let mut go = None;
    if !users.is_empty() {
        ui.separator();
        ui.text_disabled(format!("Named by ({})", users.len()));
        for (i, (from, record)) in users.iter().enumerate() {
            let what = doc.entry_label(*from).unwrap_or_else(|| "?".to_string());
            if ui.selectable(format!("{} <- {what}  {from:#018x}###user{i}", links::kind_label(&links::kind(record)))) {
                go = Some(*from);
            }
        }
    }
    go.and_then(|h| doc.select_entry(h, project))
}

/// A combo of the kinds of link the game's map files have; returns the one chosen, when one is.
fn kind_combo(ui: &Ui, label: &str, kinds: &[Kind], now: Option<&Kind>) -> Option<Kind> {
    let preview = now.map_or_else(String::new, links::kind_label);
    let _combo = ui.begin_combo(label, preview)?;
    let mut chosen = None;
    for k in kinds {
        if ui.selectable_config(links::kind_label(k)).selected(Some(k) == now).build() {
            chosen = Some(k.clone());
        }
    }
    chosen
}

/// A combo of the entries of the map file, searched by type or hash; returns the one chosen, when one is.
fn entry_combo(ui: &Ui, label: &str, entries: &[(u64, String)], now: Option<u64>, search: &mut String) -> Option<u64> {
    let named = |h: u64| entries.iter().find(|e| e.0 == h).map_or("?", |e| e.1.as_str()).to_string();
    let preview = now.map_or_else(String::new, |h| format!("{}  {h:#018x}", named(h)));
    let _combo = ui.begin_combo(label, preview)?;
    ui.input_text("##search", search).hint("type or hash").build();
    let needle = search.to_lowercase();
    let mut chosen = None;
    for (hash, gyaml) in entries {
        let text = format!("{gyaml}  {hash:#018x}");
        if !needle.is_empty() && !text.to_lowercase().contains(&needle) {
            continue;
        }
        if ui.selectable_config(&text).selected(Some(*hash) == now).build() {
            chosen = Some(*hash);
        }
    }
    chosen
}

/// Where an actor the game spawned at run time is, to look at (it has no map entry to edit).
fn runtime(ui: &Ui, actor: u64) {
    let placed = super::with(|b| b.runtime_placed(actor)).flatten();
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
