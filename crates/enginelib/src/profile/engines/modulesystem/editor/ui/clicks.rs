// Clicks in the game's picture: what they select.

use super::*;

/// How far the mouse may move in a click (pixels).
const CLICK: f32 = 4.0;

/// A click in the game's picture selects what is there; where there is nothing, nothing any more. What is there is
/// looked for from the press on, so it is known by the time the button is let go.
/// Origin dots of the shown primitive models (actors without a model of their own), as Blender draws object origins
/// (its theme's "Object Origin Size", 6 points): drawn over the Game window; the one under `mouse` (its dot, or a box's
/// edge within the drawn line's width), if any.
fn origin_under(ui: &Ui, st: &State, mouse: [f32; 2]) -> Option<u64> {
    const ORIGIN_SIZE: f32 = 6.0;
    // The wireframe's colour (debug_draw), faint.
    const AREA_FACE: [f32; 4] = [0.7, 0.7, 0.7, 0.04];
    let origins = super::super::debug_draw::origins();
    if origins.is_empty() || !crate::host::workspace::is_active() {
        return None;
    }
    let near_edge = |a: [f32; 2], b: [f32; 2]| {
        let (d, m) = ([b[0] - a[0], b[1] - a[1]], [mouse[0] - a[0], mouse[1] - a[1]]);
        let t = ((m[0] * d[0] + m[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-6)).clamp(0.0, 1.0);
        (m[0] - t * d[0]).hypot(m[1] - t * d[1]) <= super::super::debug_draw::LINE_WIDTH
    };
    let view = super::super::main_view::view()?;
    let [gx, gy, gw, gh] = st.game;
    if gw <= 0.0 || gh <= 0.0 {
        return None;
    }
    let draw = ui.get_background_draw_list();
    let _inside = draw.push_clip_rect([st.game[0], st.game[1]], [st.game[0] + st.game[2], st.game[1] + st.game[3]], false);
    let r = ORIGIN_SIZE / 2.0;
    let mut under = None;
    for shown in origins.iter() {
        let (pre_actor, at) = (shown.pre_actor, shown.origin);
        // Faint faces, so a volume reads as one (each face whole on screen or not at all).
        for face in &shown.faces {
            let pts: Option<Vec<[f32; 2]>> = face.iter().map(|w| view.project(*w, [gw, gh]).map(|p| [p[0] + gx, p[1] + gy])).collect();
            if let Some(pts) = pts {
                draw.add_polyline(pts, AREA_FACE).filled(true).build();
            }
        }
        if under.is_none() {
            let on = |w: [f32; 3]| view.project(w, [gw, gh]).map(|p| [p[0] + gx, p[1] + gy]);
            if shown.edges.iter().any(|[a, b]| on(*a).zip(on(*b)).is_some_and(|(a, b)| near_edge(a, b))) {
                under = Some(pre_actor);
            }
        }
        let Some(p) = view.project(at, [gw, gh]) else { continue };
        let c = [p[0] + gx, p[1] + gy];
        if c[0] < gx || c[1] < gy || c[0] > gx + gw || c[1] > gy + gh {
            continue;
        }
        draw.add_circle(c, r, [1.0, 1.0, 1.0, 0.9]).filled(true).build();
        draw.add_circle(c, r, [0.0, 0.0, 0.0, 0.9]).thickness(1.0).build();
        if (mouse[0] - c[0]).hypot(mouse[1] - c[1]) <= r {
            under = Some(pre_actor);
        }
    }
    under
}

/// Dots on the selected rail's points, in its colour, its selected point larger, and the ends of that point's handle (the
/// other rails' points are drawn in the scene: debug_draw). The point or handle end under `mouse`, if any: (map file, rail,
/// point, handle end).
fn point_under(ui: &Ui, st: &State, mouse: [f32; 2]) -> Option<(String, u64, usize, Option<super::super::document::HandleEnd>)> {
    const POINT_SIZE: f32 = super::super::debug_draw::POINT_SIZE;
    const SELECTED: [f32; 4] = [1.0, 0.75, 0.1, 1.0];
    // debug_draw's handle colour.
    const HANDLE: [f32; 4] = [0.3, 0.8, 1.0, 1.0];
    if !st.show_rails || !crate::host::workspace::is_active() {
        return None;
    }
    let view = super::super::main_view::view()?;
    let [gx, gy, gw, gh] = st.game;
    if gw <= 0.0 || gh <= 0.0 {
        return None;
    }
    let draw = ui.get_background_draw_list();
    let _inside = draw.push_clip_rect([st.game[0], st.game[1]], [st.game[0] + st.game[2], st.game[1] + st.game[3]], false);
    let selected = st.document.selected_rail();
    let mut under = None;
    for (file, placed) in st.document.rail_files() {
        let rails = st.document.rails(&file).unwrap_or_default();
        if !rails_loaded(rails) {
            continue;
        }
        for rail in rails {
            let Some(hash) = crate::profile::engines::modulesystem::engine::banc::rails::hash(rail) else { continue };
            let ours = selected.filter(|s| s.file == file && s.hash == hash);
            for (i, p) in crate::profile::engines::modulesystem::engine::banc::rails::points(rail).iter().enumerate() {
                let Some(at) = crate::profile::engines::modulesystem::engine::banc::rails::position(p).and_then(|p| view.project(transform::placed_at(&placed, p), [gw, gh])) else { continue };
                let c = [at[0] + gx, at[1] + gy];
                if c[0] < gx || c[1] < gy || c[0] > gx + gw || c[1] > gy + gh {
                    continue;
                }
                let r = if ours.is_some_and(|s| s.point == Some(i)) { POINT_SIZE } else { POINT_SIZE / 2.0 };
                if ours.is_some() {
                    draw.add_circle(c, r, SELECTED).filled(true).build();
                    draw.add_circle(c, r, [0.0, 0.0, 0.0, 0.9]).thickness(1.0).build();
                }
                if under.is_none() && (mouse[0] - c[0]).hypot(mouse[1] - c[1]) <= r.max(POINT_SIZE / 2.0) {
                    under = Some((file.clone(), hash, i, None));
                }
            }
        }
    }
    // The selected point's handle ends take the click before the points.
    if let (Some(s), Some([_, back, out])) = (selected, st.document.selected_handle()) {
        use super::super::document::HandleEnd;
        for (end, at) in [(HandleEnd::Out, out), (HandleEnd::Back, back)] {
            let Some(at) = view.project(at, [gw, gh]) else { continue };
            let c = [at[0] + gx, at[1] + gy];
            let chosen = st.document.rail_handle() == Some(end);
            let r = if chosen { POINT_SIZE } else { POINT_SIZE * 0.75 };
            draw.add_circle(c, r, HANDLE).filled(true).build();
            draw.add_circle(c, r, [0.0, 0.0, 0.0, 0.9]).thickness(1.0).build();
            if (mouse[0] - c[0]).hypot(mouse[1] - c[1]) <= r {
                under = Some((s.file.clone(), s.hash, s.point.unwrap_or(0), Some(end)));
            }
        }
    }
    under
}

pub(super) fn click_select(ui: &Ui, st: &mut State, project: &Project) {
    // A click on collision, answered: the map entry it is of is selected, or the live actor that has none.
    if let Some(hit) = crate::profile::engines::modulesystem::engine::physics::physics_draw::take_hit() {
        let found = hit.and_then(|h| h.owner.map(objects::Picked::Entry).or(h.actor.map(|a| objects::Picked::Runtime(a.0))));
        st.press_pick = Some((Some(found), true));
    }
    if let Some(found) = super::super::picking::picked() {
        if let Some(p) = st.press_pick.as_mut() {
            p.0 = Some(found);
        }
    }
    let io = ui.io();
    let at = io.mouse_pos();
    let origin = origin_under(ui, st, at);
    let point = point_under(ui, st, at);
    if ui.is_mouse_clicked(MouseButton::Left) {
        // With Option held a drag moves a camera; the click that keeps a keyboard transform selects nothing.
        st.pressed = (st.game_hovered && !io.key_alt() && !st.gizmo.dragging() && !st.modal_click).then_some(at);
        let [x, y, w, h] = st.game;
        st.press_point = None;
        if st.pressed.is_some() && point.is_some() {
            // A rail's point takes the click, as an origin dot does: the selected rail's at once, another's where it is seen.
            let selected = point.as_ref().is_some_and(|p| st.document.selected_rail().is_some_and(|s| s.file == p.0 && s.hash == p.1));
            st.press_point = point;
            st.press_pick = None;
            if !selected && w > 0.0 && h > 0.0 {
                let at = [(at[0] - x) / w * 2.0 - 1.0, 1.0 - (at[1] - y) / h * 2.0];
            crate::profile::game_thread::post(move || super::super::picking::pick(at));
                st.press_pick = Some((None, false));
            }
        } else if st.pressed.is_some() && origin.is_some() {
            // An origin dot (a model-less actor's) takes the click, as Blender's origins do.
            st.press_pick = Some((Some(origin.map(objects::Picked::Entry)), false));
        } else if st.pressed.is_some() && w > 0.0 && h > 0.0 && crate::profile::engines::modulesystem::engine::physics::physics_draw::picking() && crate::profile::engines::modulesystem::engine::physics::physics_draw::shown() {
            // The ray through the pixel, against the collision drawn.
            if let Some(view) = super::super::main_view::view() {
                crate::profile::engines::modulesystem::engine::physics::physics_draw::pick(view.eye, view.ray([at[0] - x, at[1] - y], [w, h]));
            }
            st.press_pick = None;
        } else if st.pressed.is_some() && w > 0.0 && h > 0.0 {
            let at = [(at[0] - x) / w * 2.0 - 1.0, 1.0 - (at[1] - y) / h * 2.0];
                crate::profile::game_thread::post(move || super::super::picking::pick(at));
            st.press_pick = Some((None, false));
        }
    }
    if ui.is_mouse_released(MouseButton::Left) {
        let click = st.pressed.take().is_some_and(|p| (p[0] - at[0]).hypot(p[1] - at[1]) < CLICK);
        match st.press_pick.as_mut() {
            Some(p) if click => p.1 = true,
            _ => st.press_pick = None,
        }
        if !click {
            st.press_point = None;
        } else if st.press_pick.is_none() {
            select_point(st);
        }
    }
    let Some((Some(found), true)) = st.press_pick else { return };
    st.press_pick = None;
    if let Some((file, rail, i, _)) = &st.press_point {
        if super::super::main_view::view().is_some_and(|v| point_seen(&st.document, &v, st.game[3], file, *rail, *i)) {
            return select_point(st);
        }
        st.press_point = None;
    }
    match found {
        Some(objects::Picked::Runtime(actor)) => {
            st.document.select_runtime(actor);
            st.insp_sel = None;
            show_details(st, Details::Selection);
        }
        Some(objects::Picked::Entry(id)) => {
            let live = objects::live_objects();
            let label = live.iter().find(|o| o.id == id).and_then(|o| o.path.last()).map_or("", |f| f.name.as_str());
            st.document.select(id, label, project);
            st.insp_sel = Some(id);
            show_details(st, Details::Selection);
        }
        None => {
            st.document.deselect();
            st.details = Details::Selection;
            st.insp_sel = None;
        }
    }
}

/// Selects the rail point pressed.
fn select_point(st: &mut State) {
    let Some((file, rail, i, end)) = st.press_point.take() else { return };
    st.document.select_rail(&file, rail, Some(i));
    st.document.set_rail_handle(end);
    st.insp_sel = None;
    show_details(st, Details::Selection);
}

/// Whether point `i` of a rail is seen where it was clicked, in a picture `height` high: nothing drawn there is in front of
/// it, give or take the size it is drawn with (it may be halfway in the ground it is on).
fn point_seen(doc: &Document, view: &crate::profile::libs::sead::gfx::camera::View, height: f32, file: &str, rail: u64, i: usize) -> bool {
    let Some((_, placed)) = doc.rail_files().into_iter().find(|f| f.0 == file) else { return false };
    let rails = doc.rails(file).unwrap_or_default();
    let Some(rail) = rails.iter().find(|r| crate::profile::engines::modulesystem::engine::banc::rails::hash(r) == Some(rail)) else { return false };
    let Some(at) = crate::profile::engines::modulesystem::engine::banc::rails::points(rail).get(i).and_then(crate::profile::engines::modulesystem::engine::banc::rails::position) else { return false };
    let ahead = view.distance_ahead(transform::placed_at(&placed, at));
    let size = super::super::debug_draw::POINT_SIZE * 2.0 * view.up * ahead / height.max(1.0);
    super::super::picking::seen_at_pick(ahead - size)
}
