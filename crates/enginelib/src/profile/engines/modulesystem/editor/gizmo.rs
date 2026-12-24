// The handles of the selected object, as Blender's transform gizmo has them. Moving: an arrow along each axis, a square
// in each plane between two axes (moves in that plane), and a circle in the middle (moves in the view's plane). Turning:
// a ring about each axis and an outer ring about the view's direction. Sizing: a line with a cube along each of the
// object's own axes, a square in each plane between two (sizes those two), and the middle circle (sizes every way).

use super::objects::{rotation_angles, rotation_matrix, Transform, View};

type V3 = [f32; 3];
type V2 = [f32; 2];

/// How long an arrow is in the picture (of its height), and how near the mouse takes hold of a handle (pixels).
const LENGTH: f32 = 0.15;
const REACH: f32 = 9.0;
/// An arrow seen nearly end on can't be dragged, nor a ring from the side: how much of it must be across the view.
const ACROSS: f32 = 0.1;
/// Where an axis line starts (outside the middle circle), and its head: a cone (moving) of this length and radius, or
/// a cube (sizing) of this half size, all of an arrow's length.
const GAP: f32 = 0.25;
const CONE: [f32; 2] = [0.22, 0.07];
const CUBE: f32 = 0.06;
/// The sides of a cone.
const CONE_SIDES: usize = 16;
/// The sides of a ring.
pub const SIDES: usize = 48;
const SMALLEST: f32 = 0.01;
/// The plane squares: from and to how far out along their two axes (of an arrow's length).
const SQUARE: [f32; 2] = [0.25, 0.45];
/// The middle circle's radius and the outer ring's (of an arrow's length in the picture).
const MIDDLE: f32 = 0.2;
const OUTER: f32 = 1.2;

pub const AXES: [V3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// What the handles do.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Mode {
    #[default]
    Move,
    Turn,
    Size,
}

/// One handle: along (or about) an axis, in the plane across an axis (the two others), or the view's own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Axis(usize),
    Plane(usize),
    View,
}

/// How a handle is drawn: a line ending in a cone (arrow) or a cube, a closed ring, a filled square, a circle.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    Arrow,
    Cube,
    Ring,
    Square,
    Circle,
}

/// Where the mouse took hold: along an arrow or angle on a ring, a point in a plane, or a place in the picture.
#[derive(Clone, Copy)]
enum Held {
    Along(f32),
    Point(V3),
    Screen(V2),
}

/// A handle that is dragged: which, how the object was, and where the mouse took hold of it.
struct Drag {
    part: Part,
    from: Transform,
    held: Held,
}

/// A transform made from the keyboard, as Blender's G / R / S: what it does, the axis it is held to (X / Y / Z), how
/// the object was and where the mouse was when it began. It follows the mouse until it is confirmed or cancelled.
pub struct Modal {
    pub mode: Mode,
    pub axis: Option<usize>,
    from: Transform,
    start: V2,
}

#[derive(Default)]
pub struct Gizmo {
    pub mode: Mode,
    drag: Option<Drag>,
    pub modal: Option<Modal>,
}

/// A handle in the picture: which, its points, how it is drawn, and whether the mouse is on it (or drags it).
pub struct Handle {
    pub part: Part,
    pub line: Vec<V2>,
    pub shape: Shape,
    pub held: bool,
    /// Per piece of a ring: whether it is on the half toward the eye (the far half is hidden, as Blender clips its rings
    /// to the sphere they lie on). Empty for the other shapes.
    pub front: Vec<bool>,
    /// How much it shows (1 across the view, fading to 0 as an arrow turns end on or a square edge on).
    pub fade: f32,
    /// An axis's head, a cone or a cube, as the faces toward the eye, farthest first, each with how lit it is (0..1).
    pub head: Vec<(Vec<V2>, f32)>,
}

impl Gizmo {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn let_go(&mut self) {
        self.drag = None;
    }

    /// Begins a transform from the keyboard: the object at `at`, the mouse at `mouse`.
    pub fn begin_modal(&mut self, mode: Mode, at: &Transform, mouse: V2) {
        self.drag = None;
        self.modal = Some(Modal { mode, axis: None, from: *at, start: mouse });
    }

    /// Holds the keyboard transform to an axis; the same axis again frees it.
    pub fn modal_axis(&mut self, k: usize) {
        if let Some(m) = &mut self.modal {
            m.axis = if m.axis == Some(k) { None } else { Some(k) };
        }
    }

    /// Ends the keyboard transform; returns how the object was before it (to put it back when cancelled).
    pub fn end_modal(&mut self) -> Option<Transform> {
        self.modal.take().map(|m| m.from)
    }

    /// How the object is under the keyboard transform with the mouse at `mouse`: free, it moves in the view's plane,
    /// turns about the view's direction, or sizes every way by how far the mouse is from it compared with where it
    /// began; held to an axis, along that axis (sizing: the object's own).
    pub fn apply_modal(&self, view: &View, size: V2, mouse: V2) -> Option<Transform> {
        let m = self.modal.as_ref()?;
        let mut t = m.from;
        let c = view.project(t.position, size)?;
        match (m.mode, m.axis) {
            (Mode::Move, Some(k)) => {
                let (a, b) = (along(view, size, &t, AXES[k], m.start)?, along(view, size, &t, AXES[k], mouse)?);
                t.position = add(t.position, scale(AXES[k], b - a));
            }
            (Mode::Move, None) => {
                let (a, b) = (in_plane(view, size, &t, view.ahead(), m.start)?, in_plane(view, size, &t, view.ahead(), mouse)?);
                t.position = add(t.position, sub(b, a));
            }
            (Mode::Turn, axis) => {
                let angle = |p: V2| (p[1] - c[1]).atan2(p[0] - c[0]);
                let by = angle(mouse) - angle(m.start);
                // About the view's direction, or about the axis as it faces the view (a turn clockwise on screen stays one).
                let way = match axis {
                    Some(k) if dot(AXES[k], view.ahead()) < 0.0 => scale(AXES[k], -1.0),
                    Some(k) => AXES[k],
                    None => view.ahead(),
                };
                t.rotation = rotation_angles(product(about(way, by), rotation_matrix(t.rotation)));
            }
            (Mode::Size, axis) => {
                let (from, to) = ((m.start[0] - c[0]).hypot(m.start[1] - c[1]), (mouse[0] - c[0]).hypot(mouse[1] - c[1]));
                if from < 1.0 {
                    return None;
                }
                for i in (0..3).filter(|&i| axis.is_none_or(|k| k == i)) {
                    t.scale[i] = (t.scale[i] * to / from).max(SMALLEST);
                }
            }
        }
        Some(t)
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.drag.is_none() {
            self.mode = mode;
        }
    }

    /// The handles of an object at `at` in a picture of `size`, with the mouse at `mouse`.
    pub fn handles(&self, view: &View, size: V2, at: &Transform, mouse: V2) -> Vec<Handle> {
        let on = match &self.drag {
            Some(d) => Some(d.part),
            None => self.under(view, size, at, mouse),
        };
        self.parts()
            .into_iter()
            .filter_map(|part| {
                let (line, shape) = self.outline(view, size, at, part)?;
                let (front, fade) = (self.front(view, at, part), self.fade(view, at, part));
                let head = self.head(view, size, at, part);
                Some(Handle { part, line, shape, held: on == Some(part), front, fade, head })
            })
            .collect()
    }

    /// The mouse was pressed. Returns whether it takes hold of a handle.
    pub fn press(&mut self, view: &View, size: V2, at: &Transform, mouse: V2) -> bool {
        self.drag = self.under(view, size, at, mouse).and_then(|part| Some(Drag { part, from: *at, held: self.hold(view, size, at, part, mouse)? }));
        self.drag.is_some()
    }

    /// How the object is now that the mouse is there; with `all`, an axis or plane sizes alike every way.
    pub fn apply(&self, view: &View, size: V2, mouse: V2, all: bool) -> Option<Transform> {
        let d = self.drag.as_ref()?;
        let mut t = d.from;
        let now = self.hold(view, size, &d.from, d.part, mouse)?;
        match (self.mode, d.part, d.held, now) {
            (Mode::Move, Part::Axis(k), Held::Along(a), Held::Along(b)) => t.position = add(t.position, scale(AXES[k], b - a)),
            (Mode::Move, _, Held::Point(a), Held::Point(b)) => t.position = add(t.position, sub(b, a)),
            (Mode::Turn, Part::Axis(k), Held::Along(a), Held::Along(b)) => {
                t.rotation = rotation_angles(product(about(AXES[k], b - a), rotation_matrix(t.rotation)));
            }
            (Mode::Turn, Part::View, Held::Screen(a), Held::Screen(b)) => {
                let c = view.project(t.position, size)?;
                let angle = |p: V2| (p[1] - c[1]).atan2(p[0] - c[0]);
                // The picture's y goes down: a turn clockwise on screen is about the view's direction.
                t.rotation = rotation_angles(product(about(view.ahead(), angle(b) - angle(a)), rotation_matrix(t.rotation)));
            }
            (Mode::Size, Part::Axis(k), Held::Along(a), Held::Along(b)) => {
                if a.abs() < 1e-3 {
                    return None;
                }
                for i in (0..3).filter(|&i| all || i == k) {
                    t.scale[i] = (t.scale[i] * b / a).max(SMALLEST);
                }
            }
            (Mode::Size, Part::Plane(n), Held::Point(a), Held::Point(b)) => {
                let m = rotation_matrix(t.rotation);
                let own = |i: usize| [m[i], m[3 + i], m[6 + i]];
                for i in (0..3).filter(|&i| i != n) {
                    let (from, to) = (dot(sub(a, t.position), own(i)), dot(sub(b, t.position), own(i)));
                    if from.abs() < 1e-3 {
                        return None;
                    }
                    let by = to / from;
                    for j in (0..3).filter(|&j| if all { true } else { j == i }) {
                        t.scale[j] = (d.from.scale[j] * by).max(SMALLEST);
                    }
                }
            }
            (Mode::Size, Part::View, Held::Screen(a), Held::Screen(b)) => {
                let c = view.project(t.position, size)?;
                let (from, to) = ((a[0] - c[0]).hypot(a[1] - c[1]), (b[0] - c[0]).hypot(b[1] - c[1]));
                if from < 1.0 {
                    return None;
                }
                t.scale = t.scale.map(|s| (s * to / from).max(SMALLEST));
            }
            _ => return None,
        }
        Some(t)
    }

    /// The parts this mode has.
    fn parts(&self) -> Vec<Part> {
        let axes = (0..3).map(Part::Axis);
        match self.mode {
            Mode::Turn => axes.chain([Part::View]).collect(),
            _ => axes.chain((0..3).map(Part::Plane)).chain([Part::View]).collect(),
        }
    }

    /// The handle under the mouse: one whose square or middle circle it is inside, else the nearest line or ring.
    fn under(&self, view: &View, size: V2, at: &Transform, mouse: V2) -> Option<Part> {
        let far = |part: Part| {
            let (line, shape) = self.outline(view, size, at, part)?;
            let front = self.front(view, at, part);
            let near = line
                .windows(2)
                .enumerate()
                .filter(|(i, _)| front.get(*i).copied().unwrap_or(true))
                .map(|(_, l)| off(mouse, l[0], l[1]))
                .min_by(f32::total_cmp)?;
            let into = match shape {
                Shape::Square => inside(mouse, &line),
                Shape::Circle => inside(mouse, &line[..line.len() - 1]),
                _ => false,
            };
            // Inside one takes it before any line that passes there (every arrow starts in the middle).
            Some((if into { -1.0 } else { near }, part))
        };
        self.parts().into_iter().filter_map(far).filter(|f| f.0 < REACH).min_by(|a, b| a.0.total_cmp(&b.0)).map(|f| f.1)
    }

    /// For an axis ring: whether each of its pieces lies on the half toward the eye (the plane through the object across
    /// the line of sight cuts the sphere the rings lie on). Empty for the other handles.
    fn front(&self, view: &View, at: &Transform, part: Part) -> Vec<bool> {
        let (Mode::Turn, Part::Axis(k)) = (self.mode, part) else { return Vec::new() };
        let toward = normal(sub(view.eye, at.position));
        let (u, v) = (AXES[(k + 1) % 3], AXES[(k + 2) % 3]);
        (0..SIDES)
            .map(|i| {
                let (sin, cos) = ((i as f32 + 0.5) / SIDES as f32 * std::f32::consts::TAU).sin_cos();
                dot(add(scale(u, cos), scale(v, sin)), toward) >= 0.0
            })
            .collect()
    }

    /// How much a handle shows: an arrow fades as it turns end on, a square as it turns edge on (from twice the angle
    /// at which it can no longer be taken), the rest always show.
    fn fade(&self, view: &View, at: &Transform, part: Part) -> f32 {
        let toward = normal(sub(at.position, view.eye));
        let across = match (self.mode, part) {
            (Mode::Turn, _) | (_, Part::View) => return 1.0,
            (_, Part::Axis(k)) => {
                let f = dot(self.way(at, k), toward);
                (1.0 - f * f).max(0.0).sqrt()
            }
            (_, Part::Plane(n)) => dot(self.way(at, n), toward).abs(),
        };
        ((across - ACROSS) / ACROSS).clamp(0.0, 1.0)
    }

    /// While a ring is dragged, the angle turned so far as Blender shows it: a wedge in the ring's plane from where the
    /// drag took hold to where the mouse is now (its points in the picture, the middle first), and its axis.
    pub fn wedge(&self, view: &View, size: V2, mouse: V2) -> Option<(Vec<V2>, usize)> {
        let d = self.drag.as_ref()?;
        let (Mode::Turn, Part::Axis(k), Held::Along(a)) = (self.mode, d.part, d.held) else { return None };
        let Held::Along(b) = self.hold(view, size, &d.from, d.part, mouse)? else { return None };
        let p = d.from.position;
        let r = Self::long(view, &d.from);
        let (u, v) = (AXES[(k + 1) % 3], AXES[(k + 2) % 3]);
        // The short way round, as the turn applied.
        let mut by = b - a;
        by -= (by / std::f32::consts::TAU).round() * std::f32::consts::TAU;
        let steps = ((by.abs() / std::f32::consts::TAU * SIDES as f32).ceil() as usize).max(1);
        let mut points = vec![view.project(p, size)?];
        for i in 0..=steps {
            let (sin, cos) = (a + by * i as f32 / steps as f32).sin_cos();
            points.push(view.project(add(p, add(scale(u, r * cos), scale(v, r * sin))), size)?);
        }
        Some((points, k))
    }

    /// The faint disc inside the rings (turning), as Blender's: its outline in the picture.
    pub fn disc(&self, view: &View, size: V2, at: &Transform) -> Option<Vec<V2>> {
        if self.mode != Mode::Turn {
            return None;
        }
        let c = view.project(at.position, size)?;
        // The rings' size in the picture where they face the view.
        let edge = view.project(add(at.position, scale(view.right(), Self::long(view, at))), size)?;
        let r = (edge[0] - c[0]).hypot(edge[1] - c[1]);
        Some(
            (0..SIDES)
                .map(|i| {
                    let (sin, cos) = (i as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
                    [c[0] + r * cos, c[1] + r * sin]
                })
                .collect(),
        )
    }

    /// An axis's head in the picture: a cone at the end of a moving arrow, a cube at the end of a sizing line (turned
    /// with the object), as the faces toward the eye, farthest first, each lit by how much it faces the eye.
    fn head(&self, view: &View, size: V2, at: &Transform, part: Part) -> Vec<(Vec<V2>, f32)> {
        let (Mode::Move | Mode::Size, Part::Axis(k)) = (self.mode, part) else { return Vec::new() };
        let long = Self::long(view, at);
        let way = self.way(at, k);
        let end = add(at.position, scale(way, long));
        // Faces as (centre, outward normal, corners).
        let mut faces: Vec<(V3, V3, Vec<V3>)> = Vec::new();
        if self.mode == Mode::Move {
            let [length, radius] = CONE.map(|c| c * long);
            let a = normal(cross(way, if way[0].abs() < 0.9 { AXES[0] } else { AXES[1] }));
            let b = cross(way, a);
            let tip = add(end, scale(way, length));
            let rim = |i: usize| {
                let (sin, cos) = (i as f32 / CONE_SIDES as f32 * std::f32::consts::TAU).sin_cos();
                add(end, add(scale(a, radius * cos), scale(b, radius * sin)))
            };
            for i in 0..CONE_SIDES {
                let (sin, cos) = ((i as f32 + 0.5) / CONE_SIDES as f32 * std::f32::consts::TAU).sin_cos();
                let out = normal(add(scale(add(scale(a, cos), scale(b, sin)), length), scale(way, radius)));
                let corners = vec![rim(i), rim(i + 1), tip];
                faces.push((scale(add(add(corners[0], corners[1]), corners[2]), 1.0 / 3.0), out, corners));
            }
            faces.push((end, scale(way, -1.0), (0..CONE_SIDES).map(rim).collect()));
        } else {
            let h = CUBE * long;
            let c = add(end, scale(way, h));
            let axes = [self.way(at, 0), self.way(at, 1), self.way(at, 2)];
            for (i, n) in axes.iter().enumerate() {
                for side in [1.0f32, -1.0] {
                    let n = scale(*n, side);
                    let (u, v) = (axes[(i + 1) % 3], axes[(i + 2) % 3]);
                    let fc = add(c, scale(n, h));
                    let corner = |x: f32, y: f32| add(fc, add(scale(u, x * h), scale(v, y * h)));
                    faces.push((fc, n, vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]));
                }
            }
        }
        let mut shown: Vec<(f32, Vec<V2>, f32)> = faces
            .into_iter()
            .filter_map(|(centre, n, corners)| {
                let to_eye = sub(view.eye, centre);
                let lit = dot(n, normal(to_eye));
                if lit <= 0.0 {
                    return None;
                }
                let points = corners.iter().map(|&q| view.project(q, size)).collect::<Option<Vec<V2>>>()?;
                Some((dot(to_eye, to_eye), points, lit))
            })
            .collect();
        shown.sort_by(|a, b| b.0.total_cmp(&a.0));
        shown.into_iter().map(|(_, points, lit)| (points, lit)).collect()
    }

    /// An object's own axis `k` (sizing), else the world's.
    fn way(&self, at: &Transform, k: usize) -> V3 {
        match self.mode {
            Mode::Size => {
                let m = rotation_matrix(at.rotation);
                [m[k], m[3 + k], m[6 + k]]
            }
            _ => AXES[k],
        }
    }

    /// An arrow's length in the world at the object.
    fn long(view: &View, at: &Transform) -> f32 {
        dot(sub(at.position, view.eye), view.ahead()) * view.up * 2.0 * LENGTH
    }

    /// A handle's points in the picture and how it is drawn (None where it can't be dragged from here).
    fn outline(&self, view: &View, size: V2, at: &Transform, part: Part) -> Option<(Vec<V2>, Shape)> {
        let p = at.position;
        let long = Self::long(view, at);
        let toward = normal(sub(p, view.eye));
        match (self.mode, part) {
            (Mode::Turn, Part::Axis(k)) => {
                if dot(AXES[k], toward).abs() < ACROSS {
                    return None;
                }
                let (u, v) = (AXES[(k + 1) % 3], AXES[(k + 2) % 3]);
                Some((ring(view, size, p, u, v, long)?, Shape::Ring))
            }
            (_, Part::Axis(k)) => {
                let way = self.way(at, k);
                let facing = dot(way, toward);
                if 1.0 - facing * facing < ACROSS * ACROSS {
                    return None;
                }
                let shape = if self.mode == Mode::Size { Shape::Cube } else { Shape::Arrow };
                Some((vec![view.project(add(p, scale(way, GAP * long)), size)?, view.project(add(p, scale(way, long)), size)?], shape))
            }
            (_, Part::Plane(n)) => {
                if dot(self.way(at, n), toward).abs() < ACROSS {
                    return None;
                }
                let (u, v) = (self.way(at, (n + 1) % 3), self.way(at, (n + 2) % 3));
                let [a, b] = SQUARE.map(|s| s * long);
                let corner = |x: f32, y: f32| view.project(add(p, add(scale(u, x), scale(v, y))), size);
                Some((vec![corner(a, a)?, corner(b, a)?, corner(b, b)?, corner(a, b)?], Shape::Square))
            }
            (mode, Part::View) => {
                let c = view.project(p, size)?;
                let r = LENGTH * size[1] * if mode == Mode::Turn { OUTER } else { MIDDLE };
                let point = |i: usize| {
                    let (sin, cos) = (i as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
                    [c[0] + r * cos, c[1] + r * sin]
                };
                Some(((0..=SIDES).map(point).collect(), if mode == Mode::Turn { Shape::Ring } else { Shape::Circle }))
            }
        }
    }

    /// Where on a handle the mouse is: along its arrow or the angle on its ring, its point in the handle's plane, or the
    /// mouse's place.
    fn hold(&self, view: &View, size: V2, at: &Transform, part: Part, mouse: V2) -> Option<Held> {
        let (ray, between) = (view.ray(mouse, size), sub(at.position, view.eye));
        let rr = dot(ray, ray);
        let in_plane = |n: V3| {
            let rn = dot(ray, n);
            (rn * rn >= ACROSS * ACROSS * rr * 0.1).then(|| add(view.eye, scale(ray, dot(between, n) / rn)))
        };
        match (self.mode, part) {
            (Mode::Turn, Part::Axis(k)) => {
                let there = sub(in_plane(AXES[k])?, at.position);
                Some(Held::Along(dot(there, AXES[(k + 2) % 3]).atan2(dot(there, AXES[(k + 1) % 3]))))
            }
            (_, Part::Axis(k)) => {
                let way = self.way(at, k);
                let rw = dot(ray, way);
                let apart = rr - rw * rw;
                if apart < ACROSS * ACROSS * rr * 0.1 {
                    return None;
                }
                Some(Held::Along((rw * dot(ray, between) - rr * dot(way, between)) / apart))
            }
            (_, Part::Plane(n)) => Some(Held::Point(in_plane(self.way(at, n))?)),
            (Mode::Move, Part::View) => Some(Held::Point(in_plane(view.ahead())?)),
            (_, Part::View) => Some(Held::Screen(mouse)),
        }
    }
}

/// How far along `way` (through the object) the mouse's ray passes nearest; None seen end on.
fn along(view: &View, size: V2, at: &Transform, way: V3, mouse: V2) -> Option<f32> {
    let (ray, between) = (view.ray(mouse, size), sub(at.position, view.eye));
    let (rr, rw) = (dot(ray, ray), dot(ray, way));
    let apart = rr - rw * rw;
    (apart >= ACROSS * ACROSS * rr * 0.1).then(|| (rw * dot(ray, between) - rr * dot(way, between)) / apart)
}

/// Where the mouse's ray meets the plane through the object across `n`; None seen edge on.
fn in_plane(view: &View, size: V2, at: &Transform, n: V3, mouse: V2) -> Option<V3> {
    let (ray, between) = (view.ray(mouse, size), sub(at.position, view.eye));
    let (rr, rn) = (dot(ray, ray), dot(ray, n));
    (rn * rn >= ACROSS * ACROSS * rr * 0.1).then(|| add(view.eye, scale(ray, dot(between, n) / rn)))
}

/// A ring about `p` in the plane of `u` and `v`, of radius `r`, in the picture.
fn ring(view: &View, size: V2, p: V3, u: V3, v: V3, r: f32) -> Option<Vec<V2>> {
    let point = |i: usize| {
        let (sin, cos) = (i as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
        view.project(add(p, add(scale(u, r * cos), scale(v, r * sin))), size)
    };
    (0..=SIDES).map(point).collect()
}

/// The matrix (by rows) that turns by an angle about a unit axis.
fn about(a: V3, by: f32) -> [f32; 9] {
    let (s, c) = by.sin_cos();
    let t = 1.0 - c;
    let [x, y, z] = a;
    [
        t * x * x + c,
        t * x * y - s * z,
        t * x * z + s * y,
        t * x * y + s * z,
        t * y * y + c,
        t * y * z - s * x,
        t * x * z - s * y,
        t * y * z + s * x,
        t * z * z + c,
    ]
}

fn product(a: [f32; 9], b: [f32; 9]) -> [f32; 9] {
    std::array::from_fn(|i| (0..3).map(|k| a[i / 3 * 3 + k] * b[k * 3 + i % 3]).sum())
}

/// How far a point is from a line between two.
fn off(p: V2, a: V2, b: V2) -> f32 {
    let (d, e) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let t = ((e[0] * d[0] + e[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-6)).clamp(0.0, 1.0);
    (e[0] - t * d[0]).hypot(e[1] - t * d[1])
}

/// Whether a point is inside a convex polygon (either winding).
fn inside(p: V2, poly: &[V2]) -> bool {
    let side = |a: V2, b: V2| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let s: Vec<f32> = (0..poly.len()).map(|i| side(poly[i], poly[(i + 1) % poly.len()])).collect();
    s.iter().all(|&v| v >= 0.0) || s.iter().all(|&v| v <= 0.0)
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: V3, by: f32) -> V3 {
    a.map(|v| v * by)
}

fn normal(a: V3) -> V3 {
    scale(a, 1.0 / dot(a, a).sqrt().max(1e-6))
}

#[cfg(test)]
mod tests {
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

    /// An arrow's length here: 10 * 0.5 * 2 * LENGTH.
    const LONG: f32 = 1.5;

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
        assert!(g.press(&v, SIZE, &AT, pixel([1.2, 0.0, 0.0])));
        assert_eq!(g.drag.as_ref().unwrap().part, Part::Axis(0));
        assert!(near(g.apply(&v, SIZE, pixel([1.2, 0.0, 0.0]), false).unwrap().position, [0.0; 3]), "it does not jump");
        let p = g.apply(&v, SIZE, pixel([3.7, 0.0, 0.0]), false).unwrap().position;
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
        assert!(g.press(&v, SIZE, &AT, pixel([LONG, 0.0, 0.0])));
        let t = g.apply(&v, SIZE, pixel([0.0, LONG, 0.0]), false).unwrap();
        assert!(near(t.rotation, [0.0, 0.0, std::f32::consts::FRAC_PI_2]), "{:?}", t.rotation);
        assert!(g.outline(&v, SIZE, &AT, Part::Axis(0)).is_none(), "from the side");
    }

    #[test]
    fn the_outer_ring_turns_about_the_view() {
        let (v, mut g) = (view(), Gizmo { mode: Mode::Turn, ..Default::default() });
        let r = LENGTH * SIZE[1] * OUTER;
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
        assert!(g.press(&v, SIZE, &AT, pixel([1.2, 0.0, 0.0])));
        assert!(near(g.apply(&v, SIZE, pixel([2.4, 0.0, 0.0]), false).unwrap().scale, [2.0, 1.0, 1.0]));
        assert!(near(g.apply(&v, SIZE, pixel([2.4, 0.0, 0.0]), true).unwrap().scale, [2.0, 2.0, 2.0]));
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
        g.modal_axis(0);
        let p = g.apply_modal(&v, SIZE, pixel([1.0, 2.0, 0.0])).unwrap().position;
        // Along x alone, to where the mouse's ray passes nearest the axis.
        assert!(p[1] == 0.0 && p[2] == 0.0 && p[0] > 0.9 && p[0] <= 1.0, "held to x: {p:?}");
        assert!(near(g.end_modal().unwrap().position, [0.0; 3]), "cancel gives back where it was");
        let c = pixel([0.0; 3]);
        g.begin_modal(Mode::Size, &AT, [c[0] + 50.0, c[1]]);
        g.modal_axis(1);
        assert!(near(g.apply_modal(&v, SIZE, [c[0] + 100.0, c[1]]).unwrap().scale, [1.0, 2.0, 1.0]));
        g.begin_modal(Mode::Turn, &AT, [c[0] + 50.0, c[1]]);
        let t = g.apply_modal(&v, SIZE, [c[0], c[1] - 50.0]).unwrap();
        assert!(near(t.rotation, [0.0, 0.0, std::f32::consts::FRAC_PI_2]), "{:?}", t.rotation);
    }

    #[test]
    fn the_far_half_of_a_ring_is_hidden() {
        let g = Gizmo { mode: Mode::Turn, ..Default::default() };
        // Seen from +z, the ring about x (in y and z) has its +z half toward the eye.
        let front = g.front(&view(), &AT, Part::Axis(0));
        let toward_eye = |i: usize| ((i as f32 + 0.5) / SIDES as f32 * std::f32::consts::TAU).sin() >= 0.0;
        assert!((0..SIDES).all(|i| front[i] == toward_eye(i)));
        // The ring about z faces the eye whole.
        assert!(g.front(&view(), &AT, Part::Axis(2)).iter().all(|f| *f));
    }

    #[test]
    fn a_turn_shows_its_angle() {
        let (v, mut g) = (view(), Gizmo { mode: Mode::Turn, ..Default::default() });
        assert!(g.press(&v, SIZE, &AT, pixel([LONG, 0.0, 0.0])));
        let (w, k) = g.wedge(&v, SIZE, pixel([0.0, LONG, 0.0])).unwrap();
        assert_eq!(k, 2);
        assert_eq!(w[0], pixel([0.0; 3]), "from the middle");
        let near2 = |a: V2, b: V2| (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5;
        assert!(near2(w[1], pixel([LONG, 0.0, 0.0])) && near2(*w.last().unwrap(), pixel([0.0, LONG, 0.0])));
        assert_eq!(w.len(), SIDES / 4 + 2, "a quarter of the ring");
    }
}
