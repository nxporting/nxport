// The handles of the one selected, drawn over the game's picture.

use super::*;
use crate::profile::engines::modulesystem::engine::actor::runtime_placement;

/// The handles' colours: Blender 4.4's default theme (axis_x / y / z, gizmo_view_align).
const AXIS_COLORS: [[f32; 3]; 3] = [[1.0, 0.2, 0.3216], [0.5451, 0.8627, 0.0], [0.1569, 0.5647, 1.0]];
const VIEW_COLOR: [f32; 3] = [1.0, 1.0, 1.0];
/// Opacity of a handle idle and under the mouse (or dragged), Blender's.
const ALPHA: [f32; 2] = [0.6, 1.0];
/// Line widths (points), Blender's: axis lines and circles, plane outlines, rings.
const LINE: f32 = 2.0;
const PLANE_LINE: f32 = 1.0;
const RING_LINE: f32 = 3.0;
/// The turn's wedge colour, and a dragged arrow's copy where the drag began, Blender's.
const WEDGE: [f32; 4] = [0.8, 0.8, 0.8, 0.2];
const GHOST: [f32; 4] = [0.5, 0.5, 0.5, 0.5];
/// The help line's dash period (points), Blender's.
const HELP_DASH: f32 = 8.0;

fn handle_color(part: Part, held: bool) -> [f32; 4] {
    let c = match part {
        Part::Axis(k) | Part::Plane(k) => AXIS_COLORS[k],
        Part::View | Part::Ball => VIEW_COLOR,
    };
    [c[0], c[1], c[2], ALPHA[held as usize]]
}

/// What the handles move.
#[derive(Clone, Copy, PartialEq)]
enum Handled {
    Entry,
    /// An actor the game spawned at run time.
    Runtime,
    /// The selected point of a rail.
    Point,
}

/// Puts the selected object at `to`: a map entry or a rail's point through the document (undoable, saved), a runtime actor
/// live only.
fn place(st: &mut State, hash: u64, what: Handled, to: transform::Transform) {
    match what {
        Handled::Runtime => {
            crate::profile::game_thread::post(move || runtime_placement::place_runtime(hash, &to));
        }
        Handled::Entry => st.document.set(hash, to, true),
        Handled::Point => st.document.move_point(to.position, true),
    }
}

/// The selected object's handles: 1 moves it, 2 turns it, 3 sizes it (with Shift, every way alike); G / R / S do the same
/// from the keyboard; Shift+D copies it.
pub(super) fn handles(ui: &Ui, st: &mut State) {
    let view = super::super::main_view::view();
    // A rail's point, a map entry, or an actor the game spawned at run time that was made from a placement (moved live, not
    // kept).
    let point = st.document.selected_point().map(|p| (0, transform::Transform { position: p, rotation: [0.0; 3], scale: [1.0; 3] }, Handled::Point));
    let selected = point.or_else(|| st.document.selected().filter(|(_, i)| i.exists_now).map(|(hash, i)| (hash, i.now, Handled::Entry))).or_else(|| {
        let actor = st.document.runtime()?;
        // Not one the game places anew every frame (worn, carried): handles there would move nothing.
        runtime_placement::runtime_placed(actor).filter(|p| !p.set_by_game).map(|p| (actor, p.world, Handled::Runtime))
    });
    let (Some(view), Some((hash, mut now, handled))) = (view, selected) else { return st.gizmo.let_go() };
    let io = ui.io();
    // In the Game window's picture (none yet before the window's first frame).
    let [gx, gy, gw, gh] = st.game;
    if gw <= 0.0 || gh <= 0.0 {
        return st.gizmo.let_go();
    }
    let (size, mouse) = ([gw, gh], [io.mouse_pos()[0] - gx, io.mouse_pos()[1] - gy]);
    let on_screen = |p: [f32; 2]| [p[0] + gx, p[1] + gy];
    if !ui.is_mouse_down(MouseButton::Left) {
        st.gizmo.let_go();
    }
    st.gizmo.pixels_per_point = io.display_framebuffer_scale()[0];
    // Snapping while Ctrl is held (Shift too: finer), as Blender's.
    st.gizmo.snap = match (io.key_ctrl() || io.key_super(), io.key_shift()) {
        (false, _) => Snap::Off,
        (true, false) => Snap::On,
        (true, true) => Snap::Fine,
    };
    // (Not during a keyboard transform: there digits type its value.)
    if !io.want_text_input() && st.gizmo.modal.is_none() {
        for (key, mode) in [(Key::Key1, Mode::Move), (Key::Key2, Mode::Turn), (Key::Key3, Mode::Size)] {
            if ui.is_key_pressed(key) {
                st.gizmo.set_mode(mode);
            }
        }
    }
    // G / R: move, turn from the keyboard, as Blender's (sizing is the Size tool, 3: S flies the camera); X / Y / Z hold
    // it to an axis; a click or Enter keeps it, Esc or the right button puts the object back.
    st.modal_click = false;
    if !io.want_text_input() && st.game_hovered && st.gizmo.modal.is_none() && !ui.is_mouse_down(MouseButton::Right) {
        // Shift+D: a copy, moved from the keyboard right away, as Blender's (Esc leaves it where the original is).
        if io.key_shift() && ui.is_key_pressed(Key::D) {
            let copied = match handled {
                Handled::Entry => st.document.duplicate(hash).is_some(),
                Handled::Point => st.document.add_point(),
                Handled::Runtime => false,
            };
            if copied {
                st.gizmo.begin_modal(Mode::Move, &now, mouse);
            }
            return;
        }
        for (key, mode) in [(Key::G, Mode::Move), (Key::R, Mode::Turn)] {
            if ui.is_key_pressed(key) {
                st.gizmo.begin_modal(mode, &now, mouse);
            }
        }
    }
    if st.gizmo.modal.is_some() {
        for (key, k) in [(Key::X, 0), (Key::Y, 1), (Key::Z, 2)] {
            if !io.want_text_input() && ui.is_key_pressed(key) {
                st.gizmo.modal_axis(k, io.key_shift());
            }
        }
        // The middle button dragged toward an axis holds it, as Blender's.
        if ui.is_mouse_clicked(MouseButton::Middle) {
            st.pick_from = Some(mouse);
        }
        if !ui.is_mouse_down(MouseButton::Middle) {
            st.pick_from = None;
        }
        if let Some(from) = st.pick_from {
            st.gizmo.modal_pick(&view, size, from, mouse);
        }
        // A value typed in, as Blender's numeric input.
        if !io.want_text_input() {
            let digits = [Key::Key0, Key::Key1, Key::Key2, Key::Key3, Key::Key4, Key::Key5, Key::Key6, Key::Key7, Key::Key8, Key::Key9];
            let pads = [Key::Keypad0, Key::Keypad1, Key::Keypad2, Key::Keypad3, Key::Keypad4, Key::Keypad5, Key::Keypad6, Key::Keypad7, Key::Keypad8, Key::Keypad9];
            for (n, (d, p)) in digits.iter().zip(pads.iter()).enumerate() {
                if ui.is_key_pressed(*d) || ui.is_key_pressed(*p) {
                    st.gizmo.modal_type(char::from(b'0' + n as u8));
                }
            }
            for (key, c) in [(Key::Period, '.'), (Key::KeypadDecimal, '.'), (Key::Minus, '-'), (Key::KeypadSubtract, '-'), (Key::Backspace, '\u{8}')] {
                if ui.is_key_pressed(key) {
                    st.gizmo.modal_type(c);
                }
            }
        }
        if let Some(to) = st.gizmo.apply_modal(&view, size, mouse) {
            place(st, hash, handled, to);
            // Drawn where the object is going this frame, so the handles stay with the mouse.
            now = to;
        }
        if ui.is_key_pressed(Key::Escape) || ui.is_mouse_clicked(MouseButton::Right) {
            if let Some(from) = st.gizmo.end_modal() {
                place(st, hash, handled, from);
                now = from;
            }
            st.document.finish_drag();
            st.modal_click = true;
        } else if ui.is_mouse_clicked(MouseButton::Left) || ui.is_key_pressed(Key::Enter) {
            st.gizmo.end_modal();
            st.document.finish_drag();
            st.modal_click = true;
        }
    } else if ui.is_mouse_clicked(MouseButton::Left) && st.game_hovered && !io.key_alt() {
        st.gizmo.press(&view, size, &now, mouse);
    }
    if let Some(to) = st.gizmo.apply(&view, size, mouse, io.key_shift()).filter(|t| *t != now) {
        place(st, hash, handled, to);
        now = to;
    }
    let draw = ui.get_background_draw_list();
    let _inside = draw.push_clip_rect([st.game[0], st.game[1]], [st.game[0] + st.game[2], st.game[1] + st.game[3]], false);
    let over = st.game_hovered || st.gizmo.dragging();
    // Drawn as Blender 4.4 draws its transform gizmo (sizes in gizmo.rs, colours and widths above), each filled shape one
    // polygon (imgui smooths every filled shape's edge: shapes built of triangles show their seams).
    let poly = |points: &[[f32; 2]]| -> Vec<[f32; 2]> { points.iter().map(|&p| on_screen(p)).collect() };
    // Turning: while a ring is dragged, the angle turned so far.
    if let Some((wedge, k)) = st.gizmo.wedge(&view, size, mouse) {
        let w = poly(&wedge);
        // In pieces of at most a quarter turn, each convex.
        let quarter = super::super::gizmo::SIDES / 4;
        let mut i = 1;
        while i + 1 < w.len() {
            let end = (i + quarter).min(w.len() - 1);
            let piece: Vec<[f32; 2]> = std::iter::once(w[0]).chain(w[i..=end].iter().copied()).collect();
            draw.add_polyline(piece, WEDGE).filled(true).build();
            i = end;
        }
        // The lines from the middle to where the turn began (thin) and to where it is now.
        let c = handle_color(Part::Axis(k), true);
        if w.len() >= 2 {
            draw.add_line(w[0], w[1], c).thickness(1.0).build();
            draw.add_line(w[0], w[w.len() - 1], c).thickness(3.0).build();
        }
    }
    // A keyboard transform held to an axis: the axis across the view; turning or sizing: a dashed line from the middle to
    // the mouse (Blender's constraint line and help line).
    if let Some(([a, b], k)) = st.gizmo.modal_line(&view, size) {
        draw.add_line(on_screen(a), on_screen(b), handle_color(Part::Axis(k), true)).thickness(1.0).build();
    }
    // The value being typed, by the mouse (Blender shows it in the view's header).
    if let Some(m) = st.gizmo.modal.as_ref().filter(|m| !m.typed.is_empty()) {
        let axis = m.axis.map_or(String::new(), |k| format!("{}{} ", ["X", "Y", "Z"][k], if m.local { " (own)" } else { "" }));
        let unit = if m.mode == Mode::Turn { "\u{b0}" } else { "" };
        let at = on_screen([mouse[0] + 16.0, mouse[1] + 16.0]);
        draw.add_text(at, [1.0, 1.0, 1.0, 1.0], format!("{axis}{}{unit}", m.typed));
    }
    if let Some(c) = st.gizmo.modal_centre(&view, size) {
        // Blender's help line (transform_draw_cursors.cc): dashes of half an 8-point period, first in the background
        // colour at half opacity, then in the text colour over it a point up and left.
        let (c, m) = (on_screen(c), on_screen(mouse));
        let len = (m[0] - c[0]).hypot(m[1] - c[1]).max(1e-3);
        for (shift, color) in [(0.0, [0.0, 0.0, 0.0, 0.5]), (-1.0, [1.0, 1.0, 1.0, 1.0])] {
            let at = |d: f32| [c[0] + (m[0] - c[0]) * d / len + shift, c[1] + (m[1] - c[1]) * d / len + shift];
            let mut d = 0.0;
            while d < len {
                draw.add_line(at(d), at((d + HELP_DASH / 2.0).min(len)), color).thickness(1.0).build();
                d += HELP_DASH;
            }
        }
    }
    // A dragged arrow's grey copy where the drag began, as Blender's (its arrow gizmo's interaction draw).
    if let Some(g) = st.gizmo.ghost(&view, size) {
        let p = poly(&g.line);
        draw.add_line(p[0], p[1], GHOST).thickness(LINE).build();
        if g.head.len() >= 3 {
            draw.add_polyline(poly(&g.head), GHOST).filled(true).build();
        }
    }
    for h in st.gizmo.handles(&view, size, &now, mouse) {
        let held = h.held && over;
        if h.fade <= 0.0 {
            continue;
        }
        let mut color = handle_color(h.part, held);
        color[3] *= h.fade;
        let points = poly(&h.line);
        let ring = |points: &[[f32; 2]], width: f32, front: &[bool]| {
            for (i, l) in points.windows(2).enumerate() {
                // The far half shows while the ring is dragged, as Blender's.
                if st.gizmo.dragging() && held || front.get(i).copied().unwrap_or(true) {
                    draw.add_line(l[0], l[1], color).thickness(width).build();
                }
            }
        };
        match h.shape {
            Shape::Square => {
                draw.add_polyline(points.clone(), [color[0], color[1], color[2], color[3] * 0.5]).filled(true).build();
                let mut closed = points.clone();
                closed.push(points[0]);
                draw.add_polyline(closed, color).thickness(PLANE_LINE).build();
            }
            Shape::Ring => ring(&points, if matches!(h.part, Part::Axis(_)) { RING_LINE } else { LINE }, &h.front),
            Shape::Circle => ring(&points, LINE, &[]),
            // Blender draws its trackball only under the mouse, at a twentieth of a handle's opacity.
            Shape::Ball => {
                if held {
                    draw.add_polyline(points[..points.len() - 1].to_vec(), [color[0], color[1], color[2], color[3] * 0.05]).filled(true).build();
                }
            }
            Shape::Annulus => {
                ring(&points, LINE, &[]);
                let c = points.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / points.len() as f32, a[1] + p[1] / points.len() as f32]);
                let k = super::super::gizmo::ANNULUS_INNER;
                let inner: Vec<[f32; 2]> = points.iter().map(|p| [c[0] + (p[0] - c[0]) * k, c[1] + (p[1] - c[1]) * k]).collect();
                ring(&inner, LINE, &[]);
            }
            Shape::Arrow | Shape::Cube => {
                draw.add_line(points[0], points[1], color).thickness(LINE).build();
                // The head in one flat colour, as Blender's.
                if h.head.len() >= 3 {
                    draw.add_polyline(poly(&h.head), color).filled(true).build();
                }
            }
        }
    }
}
