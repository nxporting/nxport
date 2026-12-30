use super::*;

const SIZE: V2 = [1600.0, 900.0];
const AT: Transform = Transform { position: [0.0; 3], rotation: [0.0; 3], scale: [1.0; 3] };

/// From (0, 0, 10) toward the middle.
fn view() -> View {
    View { eye: [0.0, 0.0, 10.0], axes: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], up: 0.5, aspect: 16.0 / 9.0 }
}

fn pixel(p: V3) -> V2 {
    view().project(p, SIZE).unwrap()
}

fn near(a: V3, b: V3) -> bool {
    sub(a, b).iter().all(|d| d.abs() < 1e-2)
}

/// A gizmo unit here: 10 * 0.5 * 2 * UNIT / 900.
const LONG: f32 = 10.0 * 0.5 * 2.0 * UNIT / 900.0;
/// A place on the x arrow's line.
const ON: f32 = 0.8 * LONG;

#[test]
fn a_place_and_its_ray_agree() {
    let v = view();
    assert_eq!(v.project([0.0; 3], SIZE), Some([800.0, 450.0]));
    let there = add(v.eye, scale(v.ray(pixel([2.0, -1.0, 3.0]), SIZE), 7.0));
    assert!(near(there, [2.0, -1.0, 3.0]), "{there:?}");
    assert_eq!(v.project([0.0, 0.0, 11.0], SIZE), None, "behind");
}

#[test]
fn a_drag_moves_along_its_arrow_alone() {
    let (v, mut g) = (view(), Gizmo::default());
    assert!(!g.press(&v, SIZE, &AT, [100.0, 100.0]));
    assert!(g.press(&v, SIZE, &AT, pixel([ON, 0.0, 0.0])));
    assert_eq!(g.drag.as_ref().unwrap().part, Part::Axis(0));
    assert!(near(g.apply(&v, SIZE, pixel([ON, 0.0, 0.0]), false).unwrap().position, [0.0; 3]), "it does not jump");
    let p = g.apply(&v, SIZE, pixel([ON + 2.5, 0.0, 0.0]), false).unwrap().position;
    assert!(near(p, [2.5, 0.0, 0.0]), "{p:?}");
    assert!(g.outline(&v, SIZE, &AT, Part::Axis(2)).is_none(), "end on");
}

#[test]
fn a_square_moves_in_its_plane() {
    let (v, mut g) = (view(), Gizmo::default());
    let mid = (SQUARE[0] + SQUARE[1]) / 2.0 * LONG;
    assert!(g.press(&v, SIZE, &AT, pixel([mid, mid, 0.0])));
    assert_eq!(g.drag.as_ref().unwrap().part, Part::Plane(2));
    let p = g.apply(&v, SIZE, pixel([mid + 1.0, mid - 2.0, 0.0]), false).unwrap().position;
    assert!(near(p, [1.0, -2.0, 0.0]), "{p:?}");
}

#[test]
fn the_middle_moves_in_the_views_plane() {
    let (v, mut g) = (view(), Gizmo::default());
    assert!(g.press(&v, SIZE, &AT, pixel([0.0; 3])));
    assert_eq!(g.drag.as_ref().unwrap().part, Part::View);
    let p = g.apply(&v, SIZE, pixel([0.5, 0.25, 0.0]), false).unwrap().position;
    assert!(near(p, [0.5, 0.25, 0.0]), "{p:?}");
}

#[test]
fn a_drag_turns_about_its_ring() {
    let (v, mut g) = (view(), Gizmo { mode: Mode::Turn, ..Default::default() });
    assert!(g.press(&v, SIZE, &AT, pixel([RING * LONG, 0.0, 0.0])));
    let t = g.apply(&v, SIZE, pixel([0.0, RING * LONG, 0.0]), false).unwrap();
    assert!(near(t.rotation, [0.0, 0.0, std::f32::consts::FRAC_PI_2]), "{:?}", t.rotation);
    // Seen from the side, a ring is drawn (as Blender's) but not taken.
    assert!(g.outline(&v, SIZE, &AT, Part::Axis(0)).is_some());
    assert_ne!(g.under(&v, SIZE, &AT, pixel([0.0, 0.5 * LONG, 0.0])), Some(Part::Axis(0)), "from the side");
}

#[test]
fn the_outer_ring_turns_about_the_view() {
    let (v, mut g) = (view(), Gizmo { mode: Mode::Turn, ..Default::default() });
    let r = UNIT * OUTER;
    let c = pixel([0.0; 3]);
    assert!(g.press(&v, SIZE, &AT, [c[0] + r, c[1]]));
    assert_eq!(g.drag.as_ref().unwrap().part, Part::View);
    // A quarter turn up the picture (counter-clockwise as seen) turns the object a quarter about +z.
    let t = g.apply(&v, SIZE, [c[0], c[1] - r], false).unwrap();
    assert!(near(t.rotation, [0.0, 0.0, std::f32::consts::FRAC_PI_2]), "{:?}", t.rotation);
}

#[test]
fn a_drag_sizes_the_way_it_goes() {
    let (v, mut g) = (view(), Gizmo { mode: Mode::Size, ..Default::default() });
    assert!(g.press(&v, SIZE, &AT, pixel([ON, 0.0, 0.0])));
    assert!(near(g.apply(&v, SIZE, pixel([2.0 * ON, 0.0, 0.0]), false).unwrap().scale, [2.0, 1.0, 1.0]));
    assert!(near(g.apply(&v, SIZE, pixel([2.0 * ON, 0.0, 0.0]), true).unwrap().scale, [2.0, 2.0, 2.0]));
    assert!(g.apply(&v, SIZE, pixel([-5.0, 0.0, 0.0]), false).unwrap().scale[0] > 0.0);
}

#[test]
fn the_middle_sizes_every_way() {
    let (v, mut g) = (view(), Gizmo { mode: Mode::Size, ..Default::default() });
    let c = pixel([0.0; 3]);
    assert!(g.press(&v, SIZE, &AT, [c[0] + 10.0, c[1]]));
    let t = g.apply(&v, SIZE, [c[0] + 20.0, c[1]], false).unwrap();
    assert!(near(t.scale, [2.0, 2.0, 2.0]), "{:?}", t.scale);
}

#[test]
fn keyboard_transforms_follow_the_mouse() {
    let v = view();
    let mut g = Gizmo::default();
    g.begin_modal(Mode::Move, &AT, pixel([0.0; 3]));
    let p = g.apply_modal(&v, SIZE, pixel([1.0, 2.0, 0.0])).unwrap().position;
    assert!(near(p, [1.0, 2.0, 0.0]), "free: {p:?}");
    g.modal_axis(0, false);
    let p = g.apply_modal(&v, SIZE, pixel([1.0, 2.0, 0.0])).unwrap().position;
    // Along x alone, to where the mouse's ray passes nearest the axis.
    assert!(p[1] == 0.0 && p[2] == 0.0 && p[0] > 0.9 && p[0] <= 1.0, "held to x: {p:?}");
    assert!(near(g.end_modal().unwrap().position, [0.0; 3]), "cancel gives back where it was");
    let c = pixel([0.0; 3]);
    g.begin_modal(Mode::Size, &AT, [c[0] + 50.0, c[1]]);
    g.modal_axis(1, false);
    assert!(near(g.apply_modal(&v, SIZE, [c[0] + 100.0, c[1]]).unwrap().scale, [1.0, 2.0, 1.0]));
    g.begin_modal(Mode::Turn, &AT, [c[0] + 50.0, c[1]]);
    let t = g.apply_modal(&v, SIZE, [c[0], c[1] - 50.0]).unwrap();
    assert!(near(t.rotation, [0.0, 0.0, std::f32::consts::FRAC_PI_2]), "{:?}", t.rotation);
}

#[test]
fn the_far_half_of_a_ring_is_hidden() {
    let g = Gizmo { mode: Mode::Turn, ..Default::default() };
    // Seen from +z, the ring about x (in y and z) has its +z half toward the eye.
    let front = g.front(&view(), Part::Axis(0));
    let toward_eye = |i: usize| ((i as f32 + 0.5) / SIDES as f32 * std::f32::consts::TAU).sin() >= 0.0;
    assert!((0..SIDES).all(|i| front[i] == toward_eye(i)));
    // The ring about z faces the eye whole.
    assert!(g.front(&view(), Part::Axis(2)).iter().all(|f| *f));
}

#[test]
fn a_turn_shows_its_angle() {
    let (v, mut g) = (view(), Gizmo { mode: Mode::Turn, ..Default::default() });
    assert!(g.press(&v, SIZE, &AT, pixel([RING * LONG, 0.0, 0.0])));
    let (w, k) = g.wedge(&v, SIZE, pixel([0.0, RING * LONG, 0.0])).unwrap();
    assert_eq!(k, 2);
    assert_eq!(w[0], pixel([0.0; 3]), "from the middle");
    let near2 = |a: V2, b: V2| (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5;
    assert!(near2(w[1], pixel([RING * LONG, 0.0, 0.0])) && near2(*w.last().unwrap(), pixel([0.0, RING * LONG, 0.0])));
    assert_eq!(w.len(), SIDES / 4 + 2, "a quarter of the ring");
}

#[test]
fn the_trackball_turns_freely() {
    let (v, mut g) = (view(), Gizmo { mode: Mode::Turn, ..Default::default() });
    let c = pixel([0.0; 3]);
    // Inside the rings, away from every ring: the trackball.
    assert!(g.press(&v, SIZE, &AT, [c[0] + 0.3 * UNIT, c[1] + 0.3 * UNIT]));
    assert_eq!(g.drag.as_ref().unwrap().part, Part::Ball);
    // 20 points to the right on a display of one pixel a point: about the view's up (y here), 20 * BALL_TURN.
    let t = g.apply(&v, SIZE, [c[0] + 0.3 * UNIT + 20.0, c[1] + 0.3 * UNIT], false).unwrap();
    assert!(near(t.rotation, [0.0, 20.0 * BALL_TURN, 0.0]), "{:?}", t.rotation);
}

#[test]
fn an_axis_key_cycles_world_own_free() {
    let v = view();
    let mut g = Gizmo::default();
    // Turned a quarter about z: its own x is the world's y.
    let at = Transform { rotation: [0.0, 0.0, std::f32::consts::FRAC_PI_2], ..AT };
    g.begin_modal(Mode::Move, &at, pixel([0.0; 3]));
    g.modal_axis(0, false);
    let p = g.apply_modal(&v, SIZE, pixel([1.0, 1.0, 0.0])).unwrap().position;
    assert!(p[1].abs() < 1e-3 && p[0] > 0.5, "world x: {p:?}");
    g.modal_axis(0, false);
    let p = g.apply_modal(&v, SIZE, pixel([1.0, 1.0, 0.0])).unwrap().position;
    assert!(p[0].abs() < 1e-3 && p[1] > 0.5, "own x (world y): {p:?}");
    g.modal_axis(0, false);
    assert_eq!(g.modal.as_ref().unwrap().axis, None, "free");
}

#[test]
fn shift_axis_holds_the_plane_and_ctrl_steps_moves() {
    let v = view();
    let mut g = Gizmo::default();
    g.begin_modal(Mode::Move, &AT, pixel([0.0; 3]));
    g.modal_axis(2, true);
    let p = g.apply_modal(&v, SIZE, pixel([1.3, 0.7, 0.0])).unwrap().position;
    assert!(p[2].abs() < 1e-3 && p[0] > 0.5 && p[1] > 0.3, "every way but z: {p:?}");
    assert!(g.modal_line(&v, SIZE).is_none());
    g.snap = Snap::On;
    let p = g.apply_modal(&v, SIZE, pixel([1.3, 0.7, 0.0])).unwrap().position;
    assert!(near(p, [1.0, 1.0, 0.0]), "whole steps: {p:?}");
    g.modal_axis(0, false);
    g.snap = Snap::Fine;
    let p = g.apply_modal(&v, SIZE, pixel([1.34, 0.0, 0.0])).unwrap().position;
    assert!(near(p, [1.3, 0.0, 0.0]), "tenths along x: {p:?}");
}

#[test]
fn the_middle_button_picks_the_axis_dragged_toward() {
    let v = view();
    let mut g = Gizmo::default();
    g.begin_modal(Mode::Move, &AT, pixel([0.0; 3]));
    let (c, y) = (pixel([0.0; 3]), pixel([0.0, 1.0, 0.0]));
    g.modal_pick(&v, SIZE, c, [c[0] + 0.2 * (y[0] - c[0]), c[1] + 0.2 * (y[1] - c[1]) + 0.5]);
    assert_eq!(g.modal.as_ref().unwrap().axis, Some(1));
}

#[test]
fn a_typed_value_replaces_the_mouse() {
    let v = view();
    let mut g = Gizmo::default();
    g.begin_modal(Mode::Move, &AT, pixel([0.0; 3]));
    g.modal_axis(1, false);
    for c in "2.5".chars() {
        g.modal_type(c);
    }
    let p = g.apply_modal(&v, SIZE, pixel([7.0, 7.0, 0.0])).unwrap().position;
    assert!(near(p, [0.0, 2.5, 0.0]), "{p:?}");
    g.modal_type('-');
    assert!(near(g.apply_modal(&v, SIZE, pixel([7.0, 7.0, 0.0])).unwrap().position, [0.0, -2.5, 0.0]));
    g.begin_modal(Mode::Turn, &AT, pixel([0.0; 3]));
    g.modal_axis(2, false);
    for c in "90".chars() {
        g.modal_type(c);
    }
    let t = g.apply_modal(&v, SIZE, pixel([7.0, 7.0, 0.0])).unwrap();
    assert!(near(t.rotation, [0.0, 0.0, std::f32::consts::FRAC_PI_2]), "{:?}", t.rotation);
}

#[test]
fn snapping_steps_turns_and_sizes() {
    let (v, mut g) = (view(), Gizmo { mode: Mode::Turn, snap: Snap::On, ..Default::default() });
    g.begin_modal(Mode::Turn, &AT, [800.0 + 50.0, 450.0]);
    g.modal_axis(2, false);
    // About 37 degrees on screen: 35 with 5-degree steps.
    let a = 37f32.to_radians();
    let t = g.apply_modal(&v, SIZE, [800.0 + 50.0 * a.cos(), 450.0 + 50.0 * a.sin()]).unwrap();
    assert!((t.rotation[2].abs().to_degrees() - 35.0).abs() < 0.01, "{:?}", t.rotation);
    g.snap = Snap::Fine;
    let t = g.apply_modal(&v, SIZE, [800.0 + 50.0 * a.cos(), 450.0 + 50.0 * a.sin()]).unwrap();
    assert!((t.rotation[2].abs().to_degrees() - 37.0).abs() < 0.01, "{:?}", t.rotation);
    g.begin_modal(Mode::Size, &AT, [850.0, 450.0]);
    g.snap = Snap::On;
    assert!(near(g.apply_modal(&v, SIZE, [867.0, 450.0]).unwrap().scale, [1.3, 1.3, 1.3]));
}
