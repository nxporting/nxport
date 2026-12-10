// The editor's Dear ImGui side: a docking workspace drawn into the overlay's context on the Presentation Thread (so
// panels dock around the game, which shows through the dockspace's passthrough central node), the queued input applied
// to that context, and the panels themselves. See mod.rs for the portable core; work/docs/EDITOR_PLAN.md for the plan.
//
// Layout: a menu bar (File / View), then a dockspace over the viewport with a default split — Outliner on the left,
// Properties on the right, the game in the centre. The Map panels edit a stage's placement (bcett) through the
// File-plane pipeline (editor::bcett); Inspector (live objects via the backend) and File Override are extra panels.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use dear_imgui_rs as imgui;
use imgui::{DockLayout, DockLayoutApply, DockNodeFlags, DockSplit, Io, Key, MouseButton, Ui, WindowKey};

use super::actor_panel;
use super::backend::{self, FieldValue};
use super::bcett;
use super::document::Document;
use super::formats::byml::Byml;
use super::output::ModBuilder;
use super::InputEvent;

/// The docking window keys (stable ids), created once.
struct Keys {
    outliner: WindowKey,
    props: WindowKey,
    inspector: WindowKey,
    actor: WindowKey,
    fileov: WindowKey,
    memory: WindowKey,
}

fn keys() -> &'static Keys {
    static K: OnceLock<Keys> = OnceLock::new();
    K.get_or_init(|| Keys {
        outliner: WindowKey::new("ed_outliner", "Outliner").unwrap(),
        props: WindowKey::new("ed_props", "Properties").unwrap(),
        inspector: WindowKey::new("ed_inspector", "Inspector").unwrap(),
        actor: WindowKey::new("ed_actor", "Actor").unwrap(),
        fileov: WindowKey::new("ed_fileov", "File Override").unwrap(),
        memory: WindowKey::new("ed_memory", "Memory (RE)").unwrap(),
    })
}

struct State {
    show_outliner: bool,
    show_props: bool,
    show_inspector: bool,
    show_actor: bool,
    show_fileov: bool,
    show_memory: bool,
    // Memory navigator (live RE).
    mem_input: String,
    mem_follow: String,
    mem_base: u64,
    mem_hist: Vec<u64>,
    // Map (bcett) editing.
    path: String,
    doc: Option<Byml>,
    /// The map file `doc` is, and whether it was changed since it was loaded or saved.
    doc_path: String,
    doc_changed: bool,
    actors: Vec<String>, // Gyaml names, index-aligned with the Actors array
    filter: String,
    selected: Option<usize>,
    loaded_sel: Option<usize>,
    srt: [[f32; 3]; 3], // translate, rotate, scale of the selected actor
    // Output mod.
    out: ModBuilder,
    mod_name: String,
    status: String,
    // Inspector (live objects).
    insp: Arc<Vec<backend::EditorObject>>,
    /// The selected object's id.
    insp_sel: Option<u64>,
    insp_filter: String,
    /// The part of the Inspector the tree takes.
    insp_split: f32,
    document: Document,
    /// Scenes whose environment can be switched, with the env set chosen in each one's combo and the active one.
    env_scenes: Vec<(u64, String, Vec<(u32, String)>, usize, usize)>,
    // File Override.
    fo_target: String,
    fo_source: String,
}

impl Default for State {
    fn default() -> Self {
        State {
            show_outliner: true,
            show_props: true,
            show_inspector: false,
            show_actor: false,
            show_fileov: false,
            show_memory: false,
            mem_input: "462b028".to_string(),
            mem_follow: "0".to_string(),
            mem_base: 0,
            mem_hist: Vec::new(),
            path: "Banc/MainField/A-1_Static.bcett.byml.zs".to_string(),
            doc: None,
            doc_path: String::new(),
            doc_changed: false,
            actors: Vec::new(),
            filter: String::new(),
            selected: None,
            loaded_sel: None,
            srt: [[0.0; 3]; 3],
            out: ModBuilder::default(),
            mod_name: "nxport-editor".to_string(),
            status: String::new(),
            insp: Arc::default(),
            insp_sel: None,
            insp_filter: String::new(),
            insp_split: 0.6,
            document: Document::default(),
            env_scenes: Vec::new(),
            fo_target: String::new(),
            fo_source: String::new(),
        }
    }
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State::default()))
}

/// Draw the editor workspace. Called from the overlay while the editor has focus.
pub fn render(ui: &Ui, _w: f32, _h: f32) {
    let k = keys();
    let mut guard = state().lock().unwrap();
    let st = &mut *guard;

    // A drag ends when no widget is held any more. Dear ImGui reports Cmd as Ctrl on a Mac.
    if !ui.is_any_item_active() {
        st.document.finish_drag();
    }
    let io = ui.io();
    if (io.key_ctrl() || io.key_super()) && !io.want_text_input() && !ui.is_any_item_active() {
        if ui.is_key_pressed(Key::Z) {
            if io.key_shift() {
                st.document.redo();
            } else {
                st.document.undo();
            }
        }
        if ui.is_key_pressed(Key::S) {
            st.save();
        }
    }

    ui.main_menu_bar(|| {
        ui.menu("File", || {
            if ui.menu_item_enabled_selected_with_shortcut("Save", "Cmd+S", false, st.unsaved() > 0) {
                st.save();
            }
            if ui.menu_item_enabled_selected_no_shortcut("Discard unsaved files", false, st.out.len() > 0) {
                st.out.clear();
            }
        });
        ui.menu("Edit", || {
            if ui.menu_item_enabled_selected_with_shortcut("Undo", "Cmd+Z", false, st.document.can_undo()) {
                st.document.undo();
            }
            if ui.menu_item_enabled_selected_with_shortcut("Redo", "Shift+Cmd+Z", false, st.document.can_redo()) {
                st.document.redo();
            }
        });
        ui.menu("View", || {
            if ui.menu_item("Outliner") {
                st.show_outliner = !st.show_outliner;
            }
            if ui.menu_item("Properties") {
                st.show_props = !st.show_props;
            }
            if ui.menu_item("Inspector (live)") {
                st.show_inspector = !st.show_inspector;
            }
            if ui.menu_item("Actor (live)") {
                st.show_actor = !st.show_actor;
            }
            if ui.menu_item("File Override") {
                st.show_fileov = !st.show_fileov;
            }
            if ui.menu_item("Memory (RE)") {
                st.show_memory = !st.show_memory;
            }
            if let Some(mut on) = backend::with(|b| b.primitives_shown()).flatten() {
                ui.separator();
                if ui.menu_item_toggle_no_shortcut("Primitive models", &mut on, true) {
                    backend::with(|b| b.show_primitives(on));
                }
            }
        });
        match st.unsaved() {
            0 => {}
            1 => ui.text_disabled("1 unsaved change"),
            n => ui.text_disabled(format!("{n} unsaved changes")),
        }
        ui.text_disabled(&st.status);
    });

    // Dockspace over the viewport; the game shows through the empty central node. Default split applied only when a
    // layout doesn't already exist (so the user's own docking sticks within the session).
    let layout = DockLayout::split(
        DockSplit::Left,
        0.22,
        DockLayout::tabs([&k.outliner]),
        DockLayout::split(
            DockSplit::Right,
            0.30,
            DockLayout::tabs([&k.props, &k.actor]),
            DockLayout::Tabs(Vec::new()), // empty central node (passthrough: the game shows here)
        ),
    );
    let _ = ui
        .dockspace()
        .flags(DockNodeFlags::PASSTHRU_CENTRAL_NODE)
        .layout(&layout, DockLayoutApply::IfMissing)
        .build();

    if st.show_outliner {
        ui.window(&k.outliner).build(|| outliner(ui, st));
    }
    if st.show_props {
        ui.window(&k.props).build(|| properties(ui, st));
    }
    if st.show_inspector {
        ui.window(&k.inspector).build(|| inspector_panel(ui, st));
    }
    if st.show_actor {
        ui.window(&k.actor).build(|| actor_panel::draw(ui, &mut st.document));
    }
    if st.show_fileov {
        ui.window(&k.fileov).build(|| fileoverride_panel(ui, st));
    }
    if st.show_memory {
        ui.window(&k.memory).build(|| memory_panel(ui, st));
    }
}

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

fn outliner(ui: &Ui, st: &mut State) {
    ui.input_text("Stage", &mut st.path).build();
    if ui.button("Load") {
        st.load();
    }
    ui.same_line();
    if st.doc.is_some() {
        ui.text_disabled(format!("{} actors", st.actors.len()));
    }
    ui.separator();
    ui.input_text("Filter", &mut st.filter).hint("name…").build();
    let needle = st.filter.to_ascii_lowercase();
    for (i, name) in st.actors.iter().enumerate() {
        if !needle.is_empty() && !name.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        if ui.selectable_config(format!("{name}##{i}")).selected(st.selected == Some(i)).build() {
            st.selected = Some(i);
        }
    }
}

fn properties(ui: &Ui, st: &mut State) {
    let Some(sel) = st.selected else {
        ui.text_disabled("Select an actor in the Outliner.");
        return;
    };
    if st.loaded_sel != Some(sel) {
        st.read_srt(sel);
    }
    let name = st.actors.get(sel).cloned().unwrap_or_default();
    ui.text(name);
    ui.separator();
    // One item width for every field so Translate/Rotate/Scale and the Dynamic params share a column; a negative
    // width reserves label space on the right and tracks the panel width.
    let _iw = ui.push_item_width(-160.0);
    let mut changed = false;
    changed |= vec3(ui, "Translate", &mut st.srt[0]);
    changed |= vec3(ui, "Rotate", &mut st.srt[1]);
    changed |= vec3(ui, "Scale", &mut st.srt[2]);
    if changed {
        st.write_srt(sel);
    }
    // Identity (read-only).
    if let Some(actor) = st.actor_ref(sel) {
        if let Some(h) = actor.get("Hash").and_then(byml_u64) {
            ui.text_disabled(format!("Hash {h:#018x}"));
        }
        if let Some(h) = actor.get("SRTHash").and_then(byml_u64) {
            ui.same_line();
            ui.text_disabled(format!("SRTHash {h:#010x}"));
        }
    }
    // Per-instance parameters (Dynamic), editable by type; nested values (dict/array/binary) are read-only.
    let params = st.dynamic_params(sel);
    if !params.is_empty() {
        ui.separator();
        ui.text_disabled(format!("Dynamic ({} params)", params.len()));
        for (key, val) in &params {
            if let Some(new) = dynamic_widget(ui, key, val) {
                st.set_dynamic(sel, key, new);
            }
        }
    }
}

fn inspector_panel(ui: &Ui, st: &mut State) {
    if !backend::is_registered() {
        ui.text_disabled("No live backend for this game yet.");
        return;
    }
    let live = backend::live_objects();
    if !Arc::ptr_eq(&live, &st.insp) {
        st.insp = live;
        let chosen = std::mem::take(&mut st.env_scenes);
        st.env_scenes = backend::with(|b| b.env_sets())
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
        ui.combo_simple_string(format!("{label} environment##env{scene}"), choice, &names);
        ui.same_line();
        if ui.button(format!("Apply##env{scene}")) {
            if let Some(&(index, _)) = sets.get(*choice) {
                let scene = *scene;
                backend::with(|b| b.apply_env_set(scene, index));
            }
        }
    }
    if st.insp.is_empty() {
        let s = backend::with(|b| b.status()).unwrap_or_default();
        ui.text_disabled(if s.is_empty() { "No objects." } else { s.as_str() });
        return;
    }
    ui.input_text("Filter##insp", &mut st.insp_filter).hint("name…").build();
    let needle = st.insp_filter.to_lowercase();
    let named = |o: &&backend::EditorObject| {
        needle.is_empty()
            || o.label.to_lowercase().contains(&needle)
            || o.path.iter().any(|f| f.name.to_lowercase().contains(&needle))
    };
    let shown: Vec<&backend::EditorObject> = st.insp.iter().filter(named).collect();
    let before = st.insp_sel;
    // The selected object's fields sit under the tree, past a bar that can be dragged; an actor's are in its own window.
    let details = st.insp.iter().any(|o| Some(o.id) == before && o.kind != "Actor");
    let height = ui.content_region_avail()[1];
    let tree = if details { (height * st.insp_split).max(60.0) } else { 0.0 };
    ui.child_window("insp_tree").size([0.0, tree]).build(ui, || object_tree(ui, &shown, 0, !needle.is_empty(), &mut st.insp_sel));
    let selected = st.insp.iter().find(|o| Some(o.id) == st.insp_sel);
    if let Some(selected) = selected.filter(|o| st.insp_sel != before && o.kind == "Actor") {
        let kind = selected.path.last().map_or("", |f| f.name.as_str());
        st.document.select(selected.id, kind);
        st.show_actor = true;
    }
    if !details {
        return;
    }
    ui.invisible_button("insp_bar", [ui.content_region_avail()[0].max(1.0), 8.0]);
    if ui.is_item_active() && height > 0.0 {
        st.insp_split = (st.insp_split + ui.io().mouse_delta()[1] / height).clamp(0.1, 0.9);
    }
    if ui.is_item_hovered() || ui.is_item_active() {
        ui.set_mouse_cursor(Some(imgui::MouseCursor::ResizeNS));
    }
    ui.child_window("insp_fields").size([0.0, 0.0]).build(ui, || {
        if let Some(id) = before {
            inspector_fields(ui, id);
        }
    });
}

fn inspector_fields(ui: &Ui, id: u64) {
    ui.separator();
    for f in backend::with(|b| b.fields(id)).unwrap_or_default() {
        // The game editor's label where known, with the parameter's own name after it.
        let title = match &f.label {
            Some(l) if *l != f.name => format!("{l} ({})", f.name),
            _ => f.name.clone(),
        };
        match f.value {
            FieldValue::Bool(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Int(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Float(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Vec3(v) => ui.text(format!("{title}: [{}, {}, {}]", v[0], v[1], v[2])),
            FieldValue::Text(v) => ui.text(format!("{title}: {v}")),
            FieldValue::Opaque(v) => ui.text_disabled(format!("{title}: {v}")),
        }
        if let Some((lo, hi)) = f.range {
            ui.same_line();
            ui.text_disabled(format!("[{lo} .. {hi}]"));
        }
    }
}

/// The objects as a tree of their folders. `objs` is a run of objects sharing their first `depth` folders; `open`
/// has them all open; `sel` is the selected object's id.
fn object_tree(ui: &Ui, objs: &[&backend::EditorObject], depth: usize, open: bool, sel: &mut Option<u64>) {
    let mut i = 0;
    while i < objs.len() {
        let Some(folder) = objs[i].path.get(depth) else {
            let o = objs[i];
            let at = ui.cursor_screen_pos();
            let label = format!("{}{}###{:x}", icon_pad(ui, &o.icon), o.label, o.id);
            if ui.selectable_config(label).selected(*sel == Some(o.id)).build() {
                *sel = Some(o.id);
            }
            draw_icon(ui, &o.icon, at);
            i += 1;
            continue;
        };
        let end = i + objs[i..].iter().take_while(|o| o.path.get(depth) == Some(folder)).count();
        let at = ui.cursor_screen_pos();
        if open {
            ui.set_next_item_open(true);
        }
        // The id leaves the count out: a folder stays open when it changes.
        let node = ui.tree_node(format!("{}{} ({})###{}", icon_pad(ui, &folder.icon), folder.name, end - i, folder.name));
        draw_icon(ui, &folder.icon, [at[0] + ui.tree_node_to_label_spacing(), at[1]]);
        if let Some(_node) = node {
            object_tree(ui, &objs[i..end], depth + 1, open, sel);
        }
        i = end;
    }
}

/// Label space left for an icon drawn in front of the text: spaces covering the icon (one line height) and a gap.
fn icon_pad(ui: &Ui, icon: &Option<String>) -> String {
    if icon.is_none() {
        return String::new();
    }
    let space = ui.calc_text_size(" ")[0].max(1.0);
    " ".repeat((ui.text_line_height() * 1.4 / space).ceil() as usize)
}

/// Draw one of the game editor's icons (by the game's icon name) at the start of a text line at `at`.
fn draw_icon(ui: &Ui, icon: &Option<String>, at: [f32; 2]) {
    let Some(icon) = icon else { return };
    let h = ui.text_line_height();
    let color = |name: &str| -> Option<[f32; 4]> {
        Some(match name {
            "RED" => [0.90, 0.25, 0.25, 1.0],
            "ORENGE" | "ORANGE" => [0.95, 0.55, 0.15, 1.0],
            "YELLOW" => [0.95, 0.85, 0.20, 1.0],
            "PURPLE" => [0.65, 0.35, 0.85, 1.0],
            "BLUE" => [0.30, 0.55, 0.95, 1.0],
            "GREEN" => [0.30, 0.80, 0.40, 1.0],
            _ => return None,
        })
    };
    let dl = ui.get_window_draw_list();
    if let Some(c) = icon.strip_prefix("CIRCLE_").and_then(color) {
        dl.add_circle([at[0] + h * 0.5, at[1] + h * 0.5], h * 0.32, c).filled(true).build();
    } else if let Some(c) = icon.strip_prefix("FOLDER_").and_then(color) {
        dl.add_rect([at[0] + h * 0.1, at[1] + h * 0.3], [at[0] + h * 0.5, at[1] + h * 0.45], c).filled(true).build();
        dl.add_rect([at[0] + h * 0.1, at[1] + h * 0.4], [at[0] + h * 0.95, at[1] + h * 0.85], c).filled(true).build();
    }
}

fn fileoverride_panel(ui: &Ui, st: &mut State) {
    ui.text_disabled("Replace a RomFS file with one from disk.");
    ui.input_text("RomFS path", &mut st.fo_target).hint("Pack/Actor/…").build();
    ui.input_text("Source file", &mut st.fo_source).hint("/absolute/path").build();
    if ui.button("Stage override") {
        let target = st.fo_target.trim().trim_start_matches('/').to_string();
        if target.is_empty() {
            st.status = "enter a RomFS path".to_string();
            return;
        }
        match std::fs::read(st.fo_source.trim()) {
            Ok(bytes) => {
                let rel = format!("romfs/{target}");
                let n = bytes.len();
                st.out.set(rel.clone(), bytes);
                st.status = format!("{rel}: {n} bytes, not saved yet");
            }
            Err(e) => st.status = format!("could not read '{}': {e}", st.fo_source.trim()),
        }
    }
    ui.separator();
    ui.input_text("Mod name", &mut st.mod_name).build();
}

/// Guarded guest-memory navigator: dump memory as u64 + two f32s, follow pointers, step back. All reads are guarded and
/// never null — inspect live objects by following pointer chains from a known global and eyeballing floats.
fn memory_panel(ui: &Ui, st: &mut State) {
    let base = super::guest_base();
    if base == 0 {
        ui.text_disabled("guest not running yet");
        return;
    }
    ui.text_disabled("read-only; bounded to the guest reservation. Follow pointers, read floats to find offsets.");
    if ui.button("\u{2192} scene 0x462bc08") {
        st.mem_goto(base + 0x462bc08);
    }
    ui.separator();
    ui.input_text("main+hex", &mut st.mem_input).hint("462b028").build();
    ui.same_line();
    if ui.button("Go") {
        if let Some(off) = parse_hex(&st.mem_input) {
            st.mem_goto(base + off);
        }
    }
    ui.same_line();
    if ui.button("Go abs") {
        if let Some(a) = parse_hex(&st.mem_input) {
            st.mem_goto(a);
        }
    }
    ui.input_text("follow +hex", &mut st.mem_follow).hint("148").build();
    ui.same_line();
    if ui.button("Follow ptr") {
        if let Some(off) = parse_hex(&st.mem_follow) {
            match super::read_u64(st.mem_base.wrapping_add(off)) {
                Some(p) => st.mem_goto(p),
                None => st.status = "pointer unreadable".to_string(),
            }
        }
    }
    ui.same_line();
    if ui.button("Back") {
        if let Some(prev) = st.mem_hist.pop() {
            st.mem_base = prev;
        }
    }
    ui.separator();
    let b = st.mem_base;
    if b >= base && b < super::guest_end() {
        ui.text(format!("@ {b:#x}   (main+{:#x})", b - base));
    } else {
        ui.text(format!("@ {b:#x}", b = b));
    }
    // 0x100 bytes: each row is 8 bytes shown as a u64 (spot pointers) and as two f32s (spot Translate/Rotate/Scale).
    for i in 0..32u64 {
        let a = b.wrapping_add(i * 8);
        match super::read_u64(a) {
            Some(v) => {
                let f0 = f32::from_bits(v as u32);
                let f1 = f32::from_bits((v >> 32) as u32);
                ui.text(format!("+{:03x}  {:016x}  {:>13.4} {:>13.4}", i * 8, v, f0, f1));
            }
            None => ui.text_disabled(format!("+{:03x}  <unreadable>", i * 8)),
        }
    }
    // If this address begins a run of the game's own reflected parameters (e.g. an agl ParameterList), show them typed
    // and named — the backend walks the game's own list and accessors; the generic navigator stays game-agnostic.
    let params = backend::with(|bk| bk.params_at(b)).unwrap_or_default();
    if !params.is_empty() {
        ui.separator();
        ui.text_disabled(format!("{} parameter(s) here (name-hash : value):", params.len()));
        for f in &params {
            match &f.value {
                FieldValue::Bool(v) => ui.text(format!("{}: {v}", f.name)),
                FieldValue::Int(v) => ui.text(format!("{}: {v}", f.name)),
                FieldValue::Float(v) => ui.text(format!("{}: {v}", f.name)),
                FieldValue::Vec3(v) => ui.text(format!("{}: [{}, {}, {}]", f.name, v[0], v[1], v[2])),
                FieldValue::Text(v) => ui.text(format!("{}: {v}", f.name)),
                FieldValue::Opaque(v) => ui.text_disabled(format!("{}: {v}", f.name)),
            }
        }
    }
    if !st.status.is_empty() {
        ui.separator();
        ui.text_wrapped(&st.status);
    }
}

fn parse_hex(s: &str) -> Option<u64> {
    u64::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

/// Read a BYML value as a u64 for display (Hash/SRTHash may be stored as u64 or u32).
pub(super) fn byml_u64(b: &Byml) -> Option<u64> {
    match b {
        Byml::U64(v) => Some(*v),
        Byml::U32(v) => Some(*v as u64),
        Byml::I32(v) => Some(*v as u32 as u64),
        _ => None,
    }
}

/// A short one-line display of a scalar BYML value (for the read-only Dynamic param list).
fn fmt_scalar(b: &Byml) -> String {
    match b {
        Byml::Null => "null".to_string(),
        Byml::Bool(v) => v.to_string(),
        Byml::I32(v) => v.to_string(),
        Byml::U32(v) => v.to_string(),
        Byml::I64(v) => v.to_string(),
        Byml::U64(v) => format!("{v:#x}"),
        Byml::F32(v) => format!("{v}"),
        Byml::F64(v) => format!("{v}"),
        Byml::String(s) => s.clone(),
        Byml::Binary(b) => format!("<{} bytes>", b.len()),
        Byml::Array(a) => format!("[{} items]", a.len()),
        Byml::Dict(m) => format!("{{{} fields}}", m.len()),
        Byml::HashArray(a) => format!("[{} hashed]", a.len()),
    }
}

/// Three f32 inputs on one line with a label; returns whether any changed.
fn vec3(ui: &Ui, label: &str, v: &mut [f32; 3]) -> bool {
    ui.drag_float3(label, v)
}

/// An editable widget for one Dynamic parameter, by its BYML type; returns the new value iff the user changed it.
/// Scalars namespace their widget id with `##dyn` (so the visible label stays the key); nested values are read-only.
fn dynamic_widget(ui: &Ui, key: &str, val: &Byml) -> Option<Byml> {
    let id = |k: &str| format!("{k}##dyn");
    match val {
        Byml::Bool(b) => {
            let mut v = *b;
            ui.checkbox(id(key), &mut v).then(|| Byml::Bool(v))
        }
        Byml::F32(f) => {
            let mut v = *f;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::F32(v))
        }
        Byml::F64(f) => {
            let mut v = *f;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::F64(v))
        }
        Byml::I32(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::I32(v))
        }
        Byml::U32(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::U32(v))
        }
        Byml::I64(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::I64(v))
        }
        Byml::U64(n) => {
            let mut v = *n;
            ui.input_scalar(id(key), &mut v).build().then(|| Byml::U64(v))
        }
        Byml::String(s) => {
            let mut v = s.clone();
            ui.input_text(id(key), &mut v).build().then(|| Byml::String(v))
        }
        // A 3-float array (an offset / colour / euler triple): a vec3 input. vec3 shows the label verbatim, so pass the
        // bare key (collisions with the SRT inputs above would need a Dynamic param literally named Translate/Rotate/Scale).
        Byml::Array(a) if a.len() == 3 && a.iter().all(|x| matches!(x, Byml::F32(_))) => {
            let mut v = [a[0].as_f32()?, a[1].as_f32()?, a[2].as_f32()?];
            vec3(ui, key, &mut v)
                .then(|| Byml::Array(vec![Byml::F32(v[0]), Byml::F32(v[1]), Byml::F32(v[2])]))
        }
        other => {
            ui.bullet_text(format!("{key} = {}", fmt_scalar(other)));
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Map (bcett) state logic — drives the validated File-plane pipeline (editor::bcett).
// ---------------------------------------------------------------------------

impl State {
    fn load(&mut self) {
        // What was changed in the file loaded before is still to be saved.
        if let Err(e) = self.stage_map() {
            self.status = format!("Not loaded: {e}");
            return;
        }
        self.read_map(self.path.clone());
        self.selected = (!self.actors.is_empty()).then_some(0);
    }

    /// Reads the map file `path`, as it is to be saved.
    fn read_map(&mut self, path: String) {
        self.doc = None;
        self.doc_changed = false;
        self.actors.clear();
        self.loaded_sel = None;
        let Some(pack) = read_romfs("Pack/ZsDic.pack.zs") else {
            self.status = "Pack/ZsDic.pack.zs not found".to_string();
            return;
        };
        let Some(file) = self.out.base(&self.mod_name, &path) else {
            self.status = format!("not found in RomFS: {path}");
            return;
        };
        match bcett::load(&file, &pack, "bcett.byml.zsdic") {
            Ok(doc) => {
                self.actors = doc
                    .get("Actors")
                    .and_then(Byml::as_array)
                    .map(|a| {
                        a.iter()
                            .enumerate()
                            .map(|(i, x)| {
                                x.get("Gyaml")
                                    .and_then(Byml::as_str)
                                    .map(str::to_string)
                                    .unwrap_or_else(|| format!("actor {i}"))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.doc = Some(doc);
                self.doc_path = path;
            }
            Err(e) => self.status = format!("load failed: {e}"),
        }
    }

    fn mem_goto(&mut self, addr: u64) {
        if self.mem_base != 0 {
            self.mem_hist.push(self.mem_base);
            if self.mem_hist.len() > 64 {
                self.mem_hist.remove(0);
            }
        }
        self.mem_base = addr;
        self.status.clear();
    }

    fn actor_ref(&self, sel: usize) -> Option<&Byml> {
        self.doc.as_ref()?.get("Actors")?.as_array()?.get(sel)
    }

    fn vec3_field(&self, sel: usize, key: &str) -> [f32; 3] {
        let get = || -> Option<[f32; 3]> {
            let a = self.doc.as_ref()?.get("Actors")?.as_array()?.get(sel)?.get(key)?.as_array()?;
            Some([a.first()?.as_f32()?, a.get(1)?.as_f32()?, a.get(2)?.as_f32()?])
        };
        get().unwrap_or([0.0; 3])
    }

    fn read_srt(&mut self, sel: usize) {
        self.srt = [
            self.vec3_field(sel, "Translate"),
            self.vec3_field(sel, "Rotate"),
            self.vec3_field(sel, "Scale"),
        ];
        self.loaded_sel = Some(sel);
    }

    fn write_srt(&mut self, sel: usize) {
        let srt = self.srt;
        let Some(Byml::Dict(root)) = self.doc.as_mut() else { return };
        let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return };
        let Some(Byml::Dict(a)) = actors.get_mut(sel) else { return };
        for (key, v) in [("Translate", srt[0]), ("Rotate", srt[1]), ("Scale", srt[2])] {
            a.insert(key.to_string(), Byml::Array(vec![Byml::F32(v[0]), Byml::F32(v[1]), Byml::F32(v[2])]));
        }
        self.doc_changed = true;
    }

    /// The selected actor's Dynamic parameters (key, value), cloned for the UI to edit against. Empty if the actor has
    /// no Dynamic dict. BTreeMap order (sorted by key) matches how they are written back.
    fn dynamic_params(&self, sel: usize) -> Vec<(String, Byml)> {
        self.actor_ref(sel)
            .and_then(|a| a.get("Dynamic"))
            .and_then(Byml::as_dict)
            .map(|d| d.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }

    /// Write one edited Dynamic parameter back into the document (updates an existing key in place).
    fn set_dynamic(&mut self, sel: usize, key: &str, value: Byml) {
        let Some(Byml::Dict(root)) = self.doc.as_mut() else { return };
        let Some(Byml::Array(actors)) = root.get_mut("Actors") else { return };
        let Some(Byml::Dict(a)) = actors.get_mut(sel) else { return };
        let Some(Byml::Dict(dynamic)) = a.get_mut("Dynamic") else { return };
        dynamic.insert(key.to_string(), value);
        self.doc_changed = true;
    }

    /// Adds the loaded map file to the output mod, if it was changed.
    fn stage_map(&mut self) -> Result<(), String> {
        let Some(doc) = self.doc.as_ref().filter(|_| self.doc_changed) else { return Ok(()) };
        let pack = read_romfs("Pack/ZsDic.pack.zs").ok_or("Pack/ZsDic.pack.zs not found")?;
        let table = find_restbl().ok_or("the resource size table was not found")?;
        let sizes = self.out.base(&self.mod_name, &table).ok_or_else(|| format!("{table} not found"))?;
        let resource = self.doc_path.strip_suffix(".zs").unwrap_or(&self.doc_path);
        bcett::export_mod(&mut self.out, doc, &self.doc_path, resource, &pack, &table, &sizes)?;
        self.doc_changed = false;
        Ok(())
    }

    /// How much there is to save: changed actors, the changed map file and files to write.
    fn unsaved(&self) -> usize {
        self.document.unsaved() + self.doc_changed as usize + self.out.len()
    }

    /// Writes everything changed into the mod.
    fn save(&mut self) {
        self.status = match self.write_mod() {
            Ok(dir) => format!("Saved to {}. Loads when the game is started again.", dir.display()),
            Err(e) => format!("Not saved: {e}"),
        };
    }

    fn write_mod(&mut self) -> Result<PathBuf, String> {
        if self.unsaved() == 0 {
            return Err("nothing was changed".to_string());
        }
        // The map file first: the actors' changes go into it where it is theirs.
        self.stage_map()?;
        // In a copy: an actor's change that could not be written can still be undone.
        let mut out = self.out.clone();
        self.document.stage(&mut out, &self.mod_name)?;
        let dir = out.write(&self.mod_name)?;
        self.out.clear();
        self.document.saved();
        if self.doc.is_some() {
            self.read_map(self.doc_path.clone());
        }
        Ok(dir)
    }
}

/// Read a RomFS file's raw bytes (the base game file), by its RomFS-relative path.
fn read_romfs(rel: &str) -> Option<Vec<u8>> {
    std::fs::read(crate::game::romfs().join(rel.trim_start_matches('/'))).ok()
}

/// The game's RESTBL resource path (its version varies by build), relative to RomFS, if present.
pub(super) fn find_restbl() -> Option<String> {
    for e in std::fs::read_dir(crate::game::romfs().join("System/Resource")).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".rsizetable.zs") {
            return Some(format!("System/Resource/{name}"));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Input: queued events applied to the overlay's Dear ImGui io (Presentation Thread, before the frame).
// ---------------------------------------------------------------------------

pub fn apply_input(io: &mut Io) {
    for ev in super::drain_input() {
        match ev {
            InputEvent::MousePos(x, y) => {
                let [w, h] = io.display_size();
                io.add_mouse_pos_event([x * w, y * h]);
            }
            InputEvent::MouseButton(b, down) => {
                let btn = match b {
                    0 => MouseButton::Left,
                    1 => MouseButton::Right,
                    _ => MouseButton::Middle,
                };
                io.add_mouse_button_event(btn, down);
            }
            InputEvent::MouseWheel(x, y) => io.add_mouse_wheel_event([x, y]),
            InputEvent::Key(code, down) => {
                if let Some(key) = key_for(code) {
                    io.add_key_event(key, down);
                }
            }
            InputEvent::Char(c) => {
                if let Some(c) = char::from_u32(c) {
                    io.add_input_character(c);
                }
            }
            InputEvent::Mods { shift, ctrl, alt, sup } => {
                io.add_key_event(Key::ModShift, shift);
                io.add_key_event(Key::ModCtrl, ctrl);
                io.add_key_event(Key::ModAlt, alt);
                io.add_key_event(Key::ModSuper, sup);
            }
        }
    }
}

/// macOS virtual key codes for the keys Dear ImGui's widgets use (mirrors host/ui/window.rs::key_for).
fn key_for(code: u16) -> Option<Key> {
    Some(match code {
        48 => Key::Tab,
        123 => Key::LeftArrow,
        124 => Key::RightArrow,
        125 => Key::DownArrow,
        126 => Key::UpArrow,
        116 => Key::PageUp,
        121 => Key::PageDown,
        115 => Key::Home,
        119 => Key::End,
        117 => Key::Delete,
        51 => Key::Backspace,
        49 => Key::Space,
        36 => Key::Enter,
        76 => Key::KeypadEnter,
        53 => Key::Escape,
        0 => Key::A,
        8 => Key::C,
        9 => Key::V,
        1 => Key::S,
        7 => Key::X,
        16 => Key::Y,
        6 => Key::Z,
        _ => return None,
    })
}
