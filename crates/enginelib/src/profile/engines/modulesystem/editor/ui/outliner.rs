// The Outliner and the live parameters of what is selected in it.

use super::super::undo::Param;
use super::*;
use crate::profile::libs::agl::utl::parameter::ParamValue;

/// The Outliner: what is in the world, or the entries of any map file, loaded or not.
pub(super) fn outliner(ui: &Ui, st: &mut State) {
    let Some(_bar) = ui.tab_bar("outliner") else { return };
    if let Some(_tab) = ui.tab_item("World") {
        inspector_panel(ui, st);
    }
    let show = if std::mem::take(&mut st.show_map_file) { TabItemFlags::SET_SELECTED } else { TabItemFlags::NONE };
    if let Some(_tab) = ui.tab_item_with_flags("Banc", None, show) {
        map_file(ui, st);
    }
}

fn inspector_panel(ui: &Ui, st: &mut State) {
    if !super::super::is_installed() {
        ui.text_disabled("This game has no editor yet.");
        return;
    }
    let live = objects::live_objects();
    if !Arc::ptr_eq(&live, &st.insp) {
        st.insp = live;
        let chosen = std::mem::take(&mut st.env_scenes);
        st.env_scenes = super::super::with(|b| b.env_sets())
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, _, sets, _)| !sets.is_empty())
            .map(|(id, label, sets, active)| {
                let active = active.and_then(|a| sets.iter().position(|&(i, _)| i == a)).unwrap_or(0);
                // What was chosen stays, until the scene switches.
                let before = chosen.iter().find(|c| c.0 == id && c.2 == sets && c.4 == active);
                let choice = before.map_or(active, |c| c.3);
                (id, label, sets, choice, active)
            })
            .collect();
    }
    // Each scene's environment: switch it to one of its env sets, as the game does.
    for (scene, label, sets, choice, _) in &mut st.env_scenes {
        let names: Vec<&str> = sets.iter().map(|(_, n)| n.as_str()).collect();
        let label = format!("{label} environment");
        let style = ui.clone_style();
        let beside = ui.calc_text_size(&label)[0] + ui.calc_text_size("Apply")[0] + 2.0 * style.frame_padding()[0] + style.item_inner_spacing()[0] + style.item_spacing()[0];
        ui.set_next_item_width(-beside);
        ui.combo_simple_string(format!("{label}##env{scene}"), choice, &names);
        ui.same_line();
        if ui.button(format!("Apply##env{scene}")) {
            if let Some(&(index, _)) = sets.get(*choice) {
                let scene = *scene;
                super::super::with(|b| b.apply_env_set(scene, index));
            }
        }
    }
    if st.insp.is_empty() {
        let s = super::super::with(|b| b.status()).unwrap_or_default();
        ui.text_disabled(if s.is_empty() { "No objects." } else { s.as_str() });
        return;
    }
    ui.set_next_item_width(-1.0);
    ui.input_text("##insp_find", &mut st.insp_filter).hint("Search").build();
    let needle = st.insp_filter.to_lowercase();
    let named = |o: &&objects::EditorObject| {
        needle.is_empty()
            || o.label.to_lowercase().contains(&needle)
            || o.path.iter().flat_map(|f| f.known_as.iter().chain([&f.name])).any(|n| n.to_lowercase().contains(&needle))
    };
    let shown: Vec<&objects::EditorObject> = st.insp.iter().filter(named).collect();
    let mut picked = None;
    // Objects a component links to another listed one are shown under it.
    let listed: std::collections::BTreeSet<u64> = shown.iter().map(|o| o.id).collect();
    let mut children: std::collections::BTreeMap<u64, Vec<&objects::EditorObject>> = std::collections::BTreeMap::new();
    for o in shown.iter().filter(|o| o.under.is_some_and(|u| listed.contains(&u))) {
        children.entry(o.under.unwrap_or_default()).or_default().push(o);
    }
    let top: Vec<&objects::EditorObject> = shown.iter().copied().filter(|o| !o.under.is_some_and(|u| listed.contains(&u))).collect();
    ui.child_window("insp_tree").build(ui, || {
        // Rows packed close, as in a scene tree.
        let _tight = ui.push_style_var(dear_imgui_rs::StyleVar::ItemSpacing([6.0, 1.0]));
        object_tree(ui, &top, &children, 0, !needle.is_empty(), st.insp_sel, &mut picked)
    });
    let Some(o) = picked else { return };
    let (id, kind) = (o.id, o.kind);
    st.insp_sel = Some(id);
    let details = match kind {
        "Actor" => {
            st.document.select(id, o.path.last().map_or("", |f| f.name.as_str()), &Project::current(&st.mod_name));
            Details::Selection
        }
        // An actor the game spawned: selected as a click on it in the world selects it.
        "Runtime" => {
            st.document.select_runtime(id);
            Details::Selection
        }
        _ => Details::Object(id),
    };
    show_details(st, details);
}

/// The fields of an object of the Outliner that is not an actor.
pub(super) fn inspector_fields(ui: &Ui, st: &mut State, id: u64) {
    for f in super::super::with(|b| b.fields(id)).unwrap_or_default() {
        // The game editor's label where known, with the parameter's own name after it.
        let title = match &f.label {
            Some(l) if *l != f.name => format!("{l} ({})", f.name),
            _ => f.name.clone(),
        };
        // An agl parameter is edited in place: the running game reads it from its next read on.
        let before = match &f.value {
            FieldValue::Bool(v) => ParamValue::Bool(*v),
            FieldValue::Int(v) => ParamValue::Int(*v as i32),
            FieldValue::Float(v) => ParamValue::F32(*v),
            FieldValue::Vec2(v) => ParamValue::Vec(v.to_vec()),
            FieldValue::Vec3(v) => ParamValue::Vec(v.to_vec()),
            FieldValue::Vec4(v) | FieldValue::Color(v) => ParamValue::Vec(v.to_vec()),
            FieldValue::Text(_) | FieldValue::Opaque(_) => ParamValue::Other(0),
        };
        let mut set = |after: ParamValue| {
            if let Some(hash) = f.hash {
                st.set_param(Param { object: id, hash, before: before.clone(), after });
            }
        };
        let label = format!("{title}##{:x}{}", id, f.name);
        let (lo, hi) = f.range.unwrap_or((0.0, 0.0));
        match f.value {
            FieldValue::Bool(mut v) if f.hash.is_some() => {
                if ui.checkbox(&label, &mut v) {
                    set(ParamValue::Bool(v));
                }
            }
            FieldValue::Int(v) if f.hash.is_some() => {
                let mut i = v as i32;
                if ui.drag_int_config(&label).range(lo as i32, hi as i32).build(ui, &mut i) {
                    set(ParamValue::Int(i));
                }
            }
            FieldValue::Float(mut v) if f.hash.is_some() => {
                let speed = if f.range.is_some() { (hi - lo) / 200.0 } else { (v.abs() / 100.0).max(0.001) };
                if ui.drag_float_config(&label).range(lo, hi).speed(speed).build(ui, &mut v) {
                    set(ParamValue::F32(v));
                }
            }
            FieldValue::Vec3(mut v) if f.hash.is_some() => {
                if ui.drag_float3(&label, &mut v) {
                    set(ParamValue::Vec(v.to_vec()));
                }
            }
            FieldValue::Vec2(mut v) if f.hash.is_some() => {
                if ui.drag_float2(&label, &mut v) {
                    set(ParamValue::Vec(v.to_vec()));
                }
            }
            FieldValue::Vec4(mut v) if f.hash.is_some() => {
                if ui.drag_float4(&label, &mut v) {
                    set(ParamValue::Vec(v.to_vec()));
                }
            }
            FieldValue::Color(mut v) if f.hash.is_some() => {
                if ui.color_edit4(&label, &mut v) {
                    set(ParamValue::Vec(v.to_vec()));
                }
            }
            FieldValue::Vec2(v) => ui.text(format!("{title}: [{}, {}]", v[0], v[1])),
            FieldValue::Vec4(v) | FieldValue::Color(v) => ui.text(format!("{title}: [{}, {}, {}, {}]", v[0], v[1], v[2], v[3])),
            FieldValue::Bool(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Int(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Float(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Vec3(v) => ui.text(format!("{title}: [{}, {}, {}]", v[0], v[1], v[2])),
            FieldValue::Text(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Opaque(v) => ui.text_disabled(format!("{title}: {v}")),
        }
    }
}

/// The objects as a tree of their folders. `objs` is a run of objects sharing their first `depth` folders; `open`
/// has them all open; `sel` is the selected object's id.
fn object_tree<'a>(
    ui: &Ui,
    objs: &[&'a objects::EditorObject],
    children: &std::collections::BTreeMap<u64, Vec<&'a objects::EditorObject>>,
    depth: usize,
    open: bool,
    sel: Option<u64>,
    picked: &mut Option<&'a objects::EditorObject>,
) {
    let mut i = 0;
    while i < objs.len() {
        let Some(folder) = objs[i].path.get(depth) else {
            object_leaf(ui, objs[i], children, &objs[i].label, sel, picked);
            i += 1;
            continue;
        };
        let end = i + objs[i..].iter().take_while(|o| o.path.get(depth) == Some(folder)).count();
        let at = ui.cursor_screen_pos();
        if open {
            ui.set_next_item_open(true);
        }
        // The id leaves the count out: a folder stays open when it changes.
        let pad = icon_pad(ui, &folder.icon);
        let name = match &folder.known_as {
            Some(known_as) => format!("{known_as}, {}", folder.name),
            None => folder.name.clone(),
        };
        let node = ui.tree_node(format!("{pad}{name} ({})###{}", end - i, folder.name));
        draw_icon(ui, &folder.icon, [at[0] + ui.tree_node_to_label_spacing(), at[1]]);
        if let Some(_node) = node {
            object_tree(ui, &objs[i..end], children, depth + 1, open, sel, picked);
        }
        i = end;
    }
}

/// An object of the tree, and under it those linked to it (named by their kind, as they sit outside their folders).
fn object_leaf<'a>(
    ui: &Ui,
    o: &'a objects::EditorObject,
    children: &std::collections::BTreeMap<u64, Vec<&'a objects::EditorObject>>,
    label: &str,
    sel: Option<u64>,
    picked: &mut Option<&'a objects::EditorObject>,
) {
    let at = ui.cursor_screen_pos();
    let text = format!("{}{label}###{:x}", icon_pad(ui, &o.icon), o.id);
    match children.get(&o.id) {
        None => {
            if ui.selectable_config(text).selected(sel == Some(o.id)).build() {
                *picked = Some(o);
            }
            draw_icon(ui, &o.icon, at);
        }
        Some(under) => {
            let node = ui.tree_node_config(text).open_on_arrow(true).span_avail_width(true).selected(sel == Some(o.id)).push();
            if ui.is_item_clicked() && !ui.is_item_toggled_open() {
                *picked = Some(o);
            }
            draw_icon(ui, &o.icon, [at[0] + ui.tree_node_to_label_spacing(), at[1]]);
            if let Some(_node) = node {
                for c in under {
                    let kind = c.path.last().map_or("", |f| f.name.as_str());
                    object_leaf(ui, c, children, &format!("{kind}  {}", c.label), sel, picked);
                }
            }
        }
    }
}
