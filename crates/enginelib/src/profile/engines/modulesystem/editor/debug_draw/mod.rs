// Debug drawing: the map editor's debug drawer, run by the world layer's gsys::ModelScene::drawDebug. The actors it showed
// as primitive models (banc_primitive) as wire shapes through agl's DevTools, so the scene hides them, the rails of the map
// files it shows (the one selected over everything), and the axes of the actor selected, and a box around it, over
// everything.

mod primitives;
mod rails;

pub use self::primitives::{origins, show, shown, Shown, Visibility, LINE_WIDTH};
pub use self::rails::{show as show_rails, DrawnRail, POINT_SIZE};

use std::sync::atomic::{AtomicBool, Ordering};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use crate::profile::libs::gsys::model_scene::{is_world_layer, DebugDraw};
use crate::profile::libs::sead::hostio::{Context, PropertyEvent, Reflexible};
use crate::profile::engines::modulesystem::engine::physics::physics_draw;
use crate::profile::engines::modulesystem::engine::banc::banc_primitive::{self, Primitive, Shape, Vec3};
use crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor;
use crate::profile::libs::agl::utl::dev_tools::{self as dev, DevTools};

/// What is not selected.
const COLOR: dev::Color = [0.7, 0.7, 0.7, 1.0];
/// The selected actor's axes.
const AXIS_LENGTH: f32 = 2.0;
/// And its box.
const SELECTED_COLOR: dev::Color = [1.0, 0.75, 0.1, 1.0];

/// Shapes' edges, rails and axes are drawn as wide as the selection outline: its width in the picture shown, in pixels of
/// the scene they are drawn into.
fn width() -> f32 {
    let scene = super::main_view::viewport().map(|(_, _, w, _)| w as f32);
    match (scene, crate::gpu::picture_width()) {
        (Some(scene), Some(picture)) if scene > 0.0 => crate::gpu::outline_width() * scene / picture as f32,
        _ => crate::gpu::outline_width(),
    }
}

/// The selected actor's primitive (PreActor, hash, shape), where it has one.
static ONE: Mutex<Option<(u64, u64, Arc<Primitive>)>> = Mutex::new(None);

/// The selected PreActor and its hash.
static SELECTED: Mutex<Option<(u64, u64)>> = Mutex::new(None);

pub fn selected() -> Option<(u64, u64)> {
    *SELECTED.lock().unwrap()
}

/// Marks the PreActor `selected` (and its hash) with its axes and box while the editor has focus.
pub fn select(selected: Option<(u64, u64)>) {
    *SELECTED.lock().unwrap() = selected;
}

/// Adds the drawer to the model scenes' debug drawing.
pub fn install() {
    crate::profile::game_thread::each_frame(refresh);
    use crate::profile::libs::gsys::model_scene::{add_debug_drawer, Drawer};
    add_debug_drawer(Drawer { wants, draw, last: false });
    add_debug_drawer(Drawer { wants: wants_selected, draw: draw_selected, last: true });
}

/// The box around the lines drawn for `pre_actor`'s shape (min, max), where it is the selected one's and it has one.
pub fn shape_bounds(pre_actor: u64) -> Option<([f32; 3], [f32; 3])> {
    let (p, h, primitive) = ONE.lock().unwrap().clone().filter(|e| e.0 == pre_actor)?;
    primitives::bounds(p, h, &primitive)
}

/// As part of the game's frame.
fn refresh() {
    // The selected actor's own shape, drawn whether or not primitives are shown (an entry the editor added is not among
    // the spawned ones listed below).
    let one = SELECTED.lock().unwrap().filter(|_| crate::host::workspace::is_active()).and_then(|(p, h)| {
        let primitive = banc_primitive::lookup(&PreActor(p).type_name()?)?;
        Some((p, h, primitive))
    });
    *ONE.lock().unwrap() = one;
    primitives::refresh();
}

/// Whether there is something to draw in the layer named `layer`: in the world's, while primitive models are shown or an
/// actor is selected in the editor.
fn wants(layer: &str) -> bool {
    let editing = crate::host::workspace::is_active() && (SELECTED.lock().unwrap().is_some() || rails::any() || crate::profile::engines::modulesystem::engine::model::model_view::drawing());
    is_world_layer(layer) && (shown() || editing)
}

unsafe fn draw(d: &DebugDraw) {
    let selected = SELECTED.lock().unwrap().filter(|_| crate::host::workspace::is_active()).map(|s| s.0);
    let one = ONE.lock().unwrap().clone().filter(|e| Some(e.0) == selected);
    primitives::draw_shown(d, one, selected);
    if crate::host::workspace::is_active() {
        rails::draw(d, false);
    }
}

fn wants_selected(layer: &str) -> bool {
    wants(layer) && crate::host::workspace::is_active()
}

/// What is over everything, the other drawers' lines too: the selected rail and point, the bones, and the axes of the
/// one selected.
unsafe fn draw_selected(d: &DebugDraw) {
    rails::draw(d, true);
    draw_bones(d);
    let selected = *SELECTED.lock().unwrap();
    if let Some((pre_actor, hash)) = selected {
        // A selected primitive model is shown in the selection's colour (no box of its own then).
        let shown = ONE.lock().unwrap().as_ref().is_some_and(|e| e.0 == pre_actor);
        draw_axes(d, pre_actor, hash, !shown);
    }
}

unsafe fn draw_axes(d: &DebugDraw, pre_actor: u64, hash: u64, with_box: bool) {
    let placed = PreActor(pre_actor).placement(hash);
    let bounds = crate::profile::engines::modulesystem::editor::picking::selected_bounds(hash);
    if placed.is_none() && bounds.is_none() {
        return;
    }
    let Some((view, proj, _)) = d.view() else { return };
    let ctx = d.ctx;
    if !DevTools::apply_line_state(ctx, true) || !DevTools::begin_draw_imm(ctx, view, proj) {
        return;
    }
    // A box where the one selected has no outline (metal/outline.rs): a handle, or a GPU backend without outlines.
    if let Some(b) = bounds.filter(|_| with_box && !crate::profile::engines::modulesystem::editor::picking::outlined()) {
        DevTools::draw_bound_box_imm(ctx, &b.min, &b.max, &SELECTED_COLOR, width());
    }
    let Some((pos, rot, _)) = placed else { return };
    let mut world = [0.0f32; 12];
    for r in 0..3 {
        world[r * 4..r * 4 + 3].copy_from_slice(&rot[r * 3..r * 3 + 3]);
        world[r * 4 + 3] = pos[r];
    }
    DevTools::draw_axis_imm(ctx, &world, AXIS_LENGTH, width(), 1.0);
}

/// The bones of the actor whose model the editor shows, over everything, the selected one in the selection's colour.
unsafe fn draw_bones(d: &DebugDraw) {
    use crate::profile::engines::modulesystem::engine::model::model_view;
    if !model_view::drawing() {
        return;
    }
    let lines = model_view::lines(model_view::selected());
    if lines.is_empty() {
        return;
    }
    let Some((view, proj, _)) = d.view() else { return };
    let ctx = d.ctx;
    if !DevTools::apply_line_state(ctx, true) || !DevTools::begin_draw_imm(ctx, view, proj) {
        return;
    }
    let width = width();
    for (a, b, selected) in lines {
        let color = if selected { SELECTED_COLOR } else { COLOR };
        DevTools::draw_line_imm(ctx, &a, &b, &color, width);
    }
}

