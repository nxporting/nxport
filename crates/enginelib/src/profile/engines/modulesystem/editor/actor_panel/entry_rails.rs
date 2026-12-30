// The rails an entry is on, and a rail's points.

use super::*;

/// The rails the entry names, each by the kind of reference and the rail, which a click selects. They can be named another
/// kind, made to name another rail of the map file, removed and added.
pub(super) fn rails_section(ui: &Ui, panel: &mut Panel, doc: &mut Document, hash: u64) {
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
pub(super) fn rail_label(rail: &Byml) -> String {
    format!("{}  {} points", links::kind_label(&links::kind(rail)), rails::points(rail).len())
}

/// The selected rail: its points, which a click selects (the selected one is moved with the handles, copied and removed),
/// and the entries of its map file that name it, which a click selects.
pub(super) fn rail(ui: &Ui, doc: &mut Document, project: &Project) -> Option<u64> {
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
            Some(super::super::document::HandleEnd::Out) => "Control1",
            Some(super::super::document::HandleEnd::Back) => "Control1 mirrored",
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
