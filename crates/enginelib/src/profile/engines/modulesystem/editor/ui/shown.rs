// What the View menu shows over the world: collision, nav mesh, areas and rails.

use super::*;

const THICKNESS_STEP: f32 = 0.25;
pub(super) const THICKNESS_RANGE: (f32, f32) = (0.25, 6.0);

fn thickness_file() -> Option<std::path::PathBuf> {
    Some(crate::config::support_dir()?.join("editor_line_thickness.txt"))
}

/// Sets the thickness of every debug line and outline (a factor on their width) and keeps it for the next run.
pub(super) fn set_line_thickness(t: f32) {
    let t = t.clamp(THICKNESS_RANGE.0, THICKNESS_RANGE.1);
    crate::gpu::set_line_thickness(t);
    if let Some(f) = thickness_file() {
        let _ = std::fs::write(f, t.to_string());
    }
}

/// Ctrl+Alt+= and Ctrl+Alt+- change the thickness; the saved value is read on the first frame.
pub(super) fn line_thickness_keys(ui: &Ui) {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| {
        if let Some(t) = thickness_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| t.trim().parse::<f32>().ok()) {
            crate::gpu::set_line_thickness(t.clamp(THICKNESS_RANGE.0, THICKNESS_RANGE.1));
        }
    });
    let io = ui.io();
    if !(io.key_ctrl() && io.key_alt()) || io.want_text_input() {
        return;
    }
    let t = crate::gpu::line_thickness();
    if ui.is_key_pressed(Key::Equal) {
        set_line_thickness(t + THICKNESS_STEP);
    } else if ui.is_key_pressed(Key::Minus) {
        set_line_thickness(t - THICKNESS_STEP);
    }
}

/// The rails of the map files the game has loaded, in the world (a file read earlier stays read after its scene is gone).
/// Where the version's rail manager is not known, those of every file read.
pub(super) fn drawn_rails(doc: &Document) -> Vec<super::super::debug_draw::DrawnRail> {
    let selected = doc.selected_rail();
    let mut out = Vec::new();
    for (file, placed) in doc.rail_files() {
        let rails = doc.rails(&file).unwrap_or_default();
        if !rails_loaded(rails) {
            continue;
        }
        for rail in rails {
            let pieces = crate::profile::engines::modulesystem::engine::banc::rails::curve(rail).into_iter().map(|piece| piece.map(|p| transform::placed_at(&placed, p))).collect();
            let selected = selected.is_some_and(|s| s.file == file && Some(s.hash) == crate::profile::engines::modulesystem::engine::banc::rails::hash(rail));
            let handle = if selected { doc.selected_handle() } else { None };
            let points = if selected {
                Vec::new()
            } else {
                crate::profile::engines::modulesystem::engine::banc::rails::points(rail).iter().filter_map(crate::profile::engines::modulesystem::engine::banc::rails::position).map(|p| transform::placed_at(&placed, p)).collect()
            };
            out.push(super::super::debug_draw::DrawnRail { pieces, selected, points, handle });
        }
    }
    out
}

/// The Files window; a map double-clicked there opens in the Outliner.
/// The actor types shown as primitive models (things without a model of their own), each with how many are spawned and
/// whether it is drawn; a search narrows the list.
pub(super) fn visibility(ui: &Ui, st: &mut State) {
    if super::super::with(|b| b.primitives_shown()).flatten() != Some(true) {
        ui.text_disabled("BancPrimitiveModel is hidden (View).");
        return;
    }
    ui.set_next_item_width(-160.0);
    ui.input_text("##vis_filter", &mut st.vis_filter).hint("search types").build();
    let filter = st.vis_filter.to_lowercase();
    let types: Vec<(String, usize, bool)> =
        super::super::debug_draw::types().into_iter().filter(|t| filter.is_empty() || t.0.to_lowercase().contains(&filter)).collect();
    ui.same_line();
    if ui.button("Show all") {
        types.iter().for_each(|t| super::super::debug_draw::set_hidden(&t.0, false));
    }
    ui.same_line();
    if ui.button("Hide all") {
        types.iter().for_each(|t| super::super::debug_draw::set_hidden(&t.0, true));
    }
    ui.separator();
    ui.child_window("##vis_list").build(ui, || {
        for (name, count, hidden) in &types {
            let mut shown = !hidden;
            if ui.checkbox(format!("{name}  ({count})##vis_{name}"), &mut shown) {
                super::super::debug_draw::set_hidden(name, !shown);
            }
        }
    });
}

/// The Collision window: the entities (what collides) and the sensors (volumes that only overlap), each by what its bodies
/// are for and by layer, with how many bodies there are.
pub(super) fn collision(ui: &Ui) {
    use crate::profile::engines::modulesystem::engine::physics::physics_draw::{self, Kind};
    if !physics_draw::shown() {
        ui.text_disabled("Collision is hidden (View > Draw collision).");
        return;
    }
    let mut picking = physics_draw::picking();
    if ui.checkbox("Click picks collision##col_pick", &mut picking) {
        physics_draw::set_picking(picking);
    }
    if let Some(hit) = physics_draw::last_hit() {
        let owner = hit.owner.and_then(|o| crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor(o).type_name());
        let kind = hit.kind.map_or(String::new(), |k| format!("{}, ", kind_label(k).0));
        let layer = hit.sub_layer.map_or(hit.layer.clone(), |s| format!("{} / {s}", hit.layer));
        let of = match (owner, hit.actor) {
            (Some(n), _) => format!("entry {n}"),
            (None, Some((_, n))) => format!("{n} (made while playing)"),
            (None, None) => "no known owner".to_string(),
        };
        let rest = if hit.at_rest { ", at rest" } else { "" };
        ui.text_wrapped(format!("{kind}{layer} at {:.1} m{rest}, {of}", hit.distance));
    }
    use physics_draw::HitsOf;
    let layers = [physics_draw::layers(0), physics_draw::layers(1)];
    let name = |of: Option<HitsOf>| match of {
        None => "Everything".to_string(),
        Some(HitsOf::Picked) => "What the clicked body hits".to_string(),
        Some(HitsOf::Layer(w, l)) => {
            let layer = layers[w].get(l as usize).map_or("", |l| l.0.as_str());
            format!("What {layer} hits{}", if w == 0 { "" } else { " (sensor)" })
        }
    };
    let now = physics_draw::hits_of();
    if let Some(_open) = ui.begin_combo("Show##col_hits", name(now)) {
        let picked = physics_draw::last_hit().map(|_| HitsOf::Picked);
        let of_layers = (0..layers.len()).flat_map(|w| (0..layers[w].len() as u32).map(move |l| HitsOf::Layer(w, l)));
        for (i, of) in std::iter::once(None).chain(picked.map(Some)).chain(of_layers.map(Some)).enumerate() {
            if ui.selectable_config(format!("{}##col_hits{i}", name(of))).selected(of == now).build() {
                physics_draw::set_hits_of(of);
            }
        }
    }
    if ui.is_item_hovered() {
        ui.tooltip_text("Only the bodies the game's collision filter lets it hit.");
    }
    ui.separator();
    ui.child_window("##col_kinds").build(ui, || {
        for (world, name, about) in [
            (0, "Entities", "What collides and is simulated (world 0)"),
            (1, "Sensors", "Volumes that overlap others and never push (world 1)"),
        ] {
            let mut on = physics_draw::world_shown(world);
            if ui.checkbox(format!("{name}##col_world{world}"), &mut on) {
                physics_draw::show_world(world, on);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(about);
            }
            let _off = ui.begin_disabled_with_cond(!on);
            ui.indent();
            for kind in Kind::ALL.into_iter().filter(|k| k.world() == world) {
                let (label, about) = kind_label(kind);
                swatches(ui, &physics_draw::kind_colors(kind));
                let mut shown = physics_draw::kind_shown(kind);
                if ui.checkbox(format!("{label}  ({})##col_kind{}", physics_draw::kind_count(kind), kind as u32), &mut shown) {
                    physics_draw::show_kind(kind, shown);
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text(about);
                }
            }
            let layers = physics_draw::layers(world);
            if let Some(_open) = ui.tree_node(format!("Layers ({})##col_layers{world}", layers.len())) {
                for (i, (layer, color, count, hidden)) in layers.into_iter().enumerate() {
                    // Black is no colour: the body's kind gives it.
                    if color[..3] == [0.0; 3] {
                        let h = ui.text_line_height();
                        ui.dummy([h * 0.8, h]);
                        ui.same_line();
                    } else {
                        swatch(ui, color);
                    }
                    let mut shown = !hidden;
                    if ui.checkbox(format!("{layer}  ({count})##col_{world}_{i}"), &mut shown) {
                        physics_draw::set_layer_hidden(world, i as u32, !shown);
                    }
                }
            }
            ui.unindent();
        }
    });
}

/// A kind of collision body's name, and what it is and how it is drawn.
fn kind_label(kind: crate::profile::engines::modulesystem::engine::physics::physics_draw::Kind) -> (&'static str, &'static str) {
    use crate::profile::engines::modulesystem::engine::physics::physics_draw::Kind;
    match kind {
        Kind::Scenery => ("Static scenery", "The map sections' collision, baked into compounds (solid)"),
        Kind::Static => ("Static bodies", "Objects' own bodies that stay in place (solid)"),
        Kind::Dynamic => ("Dynamic bodies", "Moved by the simulation (solid)"),
        Kind::Keyframed => ("Kinematic bodies", "Moved by the game, pushing what they meet (dashed)"),
        Kind::Character => ("Characters", "Bodies in the character layers (solid)"),
        Kind::Helper => ("Air walls", "Invisible walls (dotted)"),
        Kind::Target => ("Targets", "What attacks can hit (dotted)"),
        Kind::Attack => ("Attacks", "What hits targets (dotted)"),
        Kind::Area => ("Areas", "Zones: indoors, water, gloom and others (outlines)"),
        Kind::Chemical => ("Chemistry", "Fire, water, electricity and what they affect (dotted)"),
        Kind::Perception => ("Perception", "What sees and hears, and what can be noticed (dotted)"),
        Kind::Sensor => ("Other sensors", "Sensors in any other layer (dotted)"),
    }
}

/// The Navmesh window: the kind of character the mesh is seen as, the sections loaded, and each material (in the colour it
/// is drawn in, with how many of the drawn faces are in it and what it is to that character).
pub(super) fn navmesh(ui: &Ui) {
    use crate::profile::engines::modulesystem::engine::physics::navmesh_draw;
    if !navmesh_draw::shown() {
        ui.text_disabled("The nav mesh is hidden (View).");
        return;
    }
    let (sections, materials) = navmesh_draw::stats();
    ui.text(format!("Sections loaded: {sections}"));
    if let Some(counts) = navmesh_draw::sources() {
        use navmesh_draw::Source;
        for (source, n) in Source::ALL.into_iter().zip(counts) {
            let (label, about) = match source {
                Source::Tile => ("Field tiles", "The field's own nav mesh, the tiles loaded now"),
                Source::Stage => ("Stage mesh", "The stage's one nav mesh"),
                Source::Object => ("Objects' meshes", "Made while playing, for single objects"),
            };
            let mut on = navmesh_draw::source_shown(source);
            if ui.checkbox(format!("{label}  ({n})##nav_source{}", source as u32), &mut on) {
                navmesh_draw::show_source(source, on);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(about);
            }
        }
    }
    let characters = navmesh_draw::characters();
    if !characters.is_empty() {
        let view = navmesh_draw::view_as();
        let name = |v: Option<usize>| v.and_then(|i| characters.get(i)).map_or("Material", |n| n.as_str());
        if let Some(_open) = ui.begin_combo("View as", name(view)) {
            for to in std::iter::once(None).chain((0..characters.len()).map(Some)) {
                if ui.selectable_config(name(to)).selected(to == view).build() {
                    navmesh_draw::set_view_as(to);
                }
            }
        }
        if ui.is_item_hovered() {
            ui.tooltip_text("By material, or by where a kind of character can go: the costs its paths are found with.");
        }
    }
    ui.separator();
    ui.child_window("##nav_materials").build(ui, || {
        use crate::profile::libs::phive::config::Passage;
        for (name, color, count, passage) in materials {
            swatch(ui, color);
            let passage = match passage {
                None => String::new(),
                Some(Passage::Cost(c)) => format!("  cost x{c}"),
                Some(Passage::LeaveOnly) => "  only left, not entered".to_string(),
                Some(Passage::Closed) => "  closed".to_string(),
            };
            ui.text(format!("{name}  ({count}){passage}"));
        }
    });
}
