// An entry's links to other entries.

use super::*;

/// The entry's links and the links to it from its map file: each by its kind and the entry at its other end, which a
/// click selects. The entry's own links can be named another kind, made to name another entry, removed and added.
pub(super) fn links_section(ui: &Ui, panel: &mut Panel, doc: &mut Document, hash: u64, project: &Project) -> Option<u64> {
    let file = doc.selected().and_then(|(_, i)| i.entry.as_ref()).map(|e| e.file.clone());
    let Some(file) = file else { return None };
    let Some(mine) = doc.links(hash) else {
        ui.text_disabled("Links: once its Banc file is read.");
        return None;
    };
    let entries = doc.entries(&file);
    let kinds = doc.link_kinds();
    let named = |h: u64| entries.iter().find(|e| e.0 == h).map_or_else(|| "not in its map file".to_string(), |e| e.1.clone());
    if let Err(why) = doc.map_file(&file) {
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

/// A combo of the kinds of link the game's map files have; returns the one chosen, when one is.
pub(super) fn kind_combo(ui: &Ui, label: &str, kinds: &[Kind], now: Option<&Kind>) -> Option<Kind> {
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
pub(super) fn entry_combo(ui: &Ui, label: &str, entries: &[(u64, String)], now: Option<u64>, search: &mut String) -> Option<u64> {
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
