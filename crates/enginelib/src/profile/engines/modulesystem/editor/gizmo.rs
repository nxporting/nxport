// The handles of the selected object, as Blender's transform gizmo has them. Moving: an arrow along each axis, a square
// in each plane between two axes (moves in that plane), and a circle in the middle (moves in the view's plane). Turning:
// a ring about each axis and an outer ring about the view's direction. Sizing: a line with a cube along each of the
// object's own axes, a square in each plane between two (sizes those two), and the middle circle (sizes every way).

use crate::profile::libs::sead::camera::View;
use crate::profile::libs::sead::transform::{rotation_angles, rotation_matrix, Transform};

type V3 = [f32; 3];
type V2 = [f32; 2];

// Sizes are Blender 4.4's (editors/transform/transform_gizmo_3d.cc, gizmo_library arrow3d / dial3d / primitive3d), in
// gizmo units: a unit is the gizmo size preference's 75 points on screen, wherever the object is.

/// A gizmo unit on screen (points), and how near the mouse takes hold of a handle (points).
const UNIT: f32 = 75.0;
const REACH: f32 = 9.0;
/// For the ray maths: how far from edge on a line or plane must be.
const ACROSS: f32 = 0.1;
/// Blender's ranges in which an axis (1 - |cos| of its angle to the view) and a plane (|cos| of its normal's) fade out:
/// hidden below the first, whole above the second.
const AXIS_FADE: [f32; 2] = [0.02, 0.1];
const PLANE_FADE: [f32; 2] = [0.175, 0.25];
/// An axis line from and to (units); its head: a cone of this length and radius beyond the end (moving), or a cube of
/// this half size just beyond it (sizing).
const STEM: [f32; 2] = [0.2, 1.0];
const CONE: [f32; 2] = [0.25, 0.06];
const CUBE: f32 = 0.05;
/// The sides of a cone (Blender's 8).
const CONE_SIDES: usize = 8;
/// The sides of a ring.
pub const SIDES: usize = 64;
const SMALLEST: f32 = 0.01;
/// The plane squares: from and to how far out along their two axes (units): Blender's diamond, of half diagonal 0.1
/// in a frame turned 45 degrees, at 0.7 along the diagonal between them: a square of side 0.2 / sqrt 2.
const SQUARE: [f32; 2] =
    [0.7 * std::f32::consts::FRAC_1_SQRT_2, 0.7 * std::f32::consts::FRAC_1_SQRT_2 + 0.2 * std::f32::consts::FRAC_1_SQRT_2];
/// The middle circle's radius (moving; sizing's inner), the rings' (turning), and the outer ring's (turning, sizing).
const MIDDLE: f32 = 0.2;
const RING: f32 = 1.0;
const OUTER: f32 = 1.2;
/// How far past the front half a ring still shows (units, Blender's DIAL_CLIP_BIAS).
const CLIP_BIAS: f32 = 0.02;
/// The trackball's turn per pixel the mouse moves (radians): Blender's.
const BALL_TURN: f32 = 0.01;

pub const AXES: [V3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// What the handles do.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Mode {
    #[default]
    Move,
    Turn,
    Size,
}

/// One handle: along (or about) an axis, in the plane across an axis (the two others), the view's own, or (turning)
/// the trackball inside the rings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Axis(usize),
    Plane(usize),
    View,
    Ball,
}

/// How a handle is drawn: a line ending in a cone (arrow) or a cube, a closed ring, a square, a circle, two circles
/// (sizing's middle: the line is the outer one, the inner one is MIDDLE / OUTER of it), or the trackball's disc (filled,
/// shown only under the mouse, as Blender's).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    Arrow,
    Cube,
    Ring,
    Square,
    Circle,
    Annulus,
    Ball,
}

/// The inner circle's share of the annulus.
pub const ANNULUS_INNER: f32 = MIDDLE / OUTER;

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
    /// Held to the object's own axis rather than the world's (the axis key pressed twice).
    pub local: bool,
    /// Held to the plane across the axis instead (Shift with the axis key): every way but that one.
    pub plane: bool,
    /// A value typed in (Blender's numeric input): distance (moving, along the held axis, else the world's x), degrees
    /// (turning, about the held axis, else the view's direction), factor (sizing); it replaces the mouse while it reads as a
    /// number.
    pub typed: String,
    from: Transform,
    start: V2,
}

/// Snapping while transforming (Blender's with Ctrl): moves in steps of SNAP_MOVE (its grid increment), turns in steps of
/// SNAP_TURN, sizes in steps of SNAP_SIZE; fine
/// (with Shift too) in a tenth or a fifth of them, as Blender's precision increments.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Snap {
    #[default]
    Off,
    On,
    Fine,
}

/// Blender's increments: the scene's snap angle (5 degrees, 1 with precision) and resize's 0.1 (0.01).
const SNAP_MOVE: [f32; 2] = [1.0, 0.1];
const SNAP_TURN: [f32; 2] = [5.0, 1.0];
const SNAP_SIZE: [f32; 2] = [0.1, 0.01];

impl Snap {
    fn step(self, steps: [f32; 2]) -> Option<f32> {
        match self {
            Snap::Off => None,
            Snap::On => Some(steps[0]),
            Snap::Fine => Some(steps[1]),
        }
    }

    /// An angle (radians) to the snap's degree steps.
    /// A distance moved, to the snap's steps.
    fn distance(self, d: f32) -> f32 {
        self.step(SNAP_MOVE).map_or(d, |s| (d / s).round() * s)
    }

    fn offset(self, v: V3) -> V3 {
        v.map(|d| self.distance(d))
    }

    fn angle(self, a: f32) -> f32 {
        self.step(SNAP_TURN).map_or(a, |d| ((a.to_degrees() / d).round() * d).to_radians())
    }

    /// A size factor to the snap's steps.
    fn factor(self, f: f32) -> f32 {
        self.step(SNAP_SIZE).map_or(f, |s| ((f / s).round() * s).max(s))
    }
}

#[derive(Default)]
pub struct Gizmo {
    pub mode: Mode,
    pub snap: Snap,
    /// The display's pixels per point (the picture's coordinates are points), for what Blender measures in pixels.
    pub pixels_per_point: f32,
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
    /// An axis's head, a cone or a cube, as its outline in the picture (drawn in one flat colour, as Blender's).
    pub head: Vec<V2>,
}

impl Gizmo {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// While a keyboard transform is held to an axis: that axis through where the object began, as two far points in
    /// the picture, and the axis (Blender draws the constraint as a line across the view).
    pub fn modal_line(&self, view: &View, size: V2) -> Option<([V2; 2], usize)> {
        let m = self.modal.as_ref()?;
        // (Held to a plane: no one line.)
        let k = m.axis.filter(|_| !m.plane)?;
        let way = Self::modal_way(m, k);
        // Far along the axis both ways, within what the view can project (in front of the eye).
        let reach = 1000.0 * Self::long(view, size, &m.from);
        let ends = [1.0f32, -1.0].map(|s| {
            let mut f = reach;
            loop {
                if let Some(p) = view.project(add(m.from.position, scale(way, s * f)), size) {
                    return Some(p);
                }
                f /= 2.0;
                if f < 1e-3 {
                    return None;
                }
            }
        });
        Some(([ends[0]?, ends[1]?], k))
    }

    /// A keyboard turn or size: the object's middle in the picture (Blender draws a dashed line from it to the mouse).
    pub fn modal_centre(&self, view: &View, size: V2) -> Option<V2> {
        let m = self.modal.as_ref().filter(|m| m.mode != Mode::Move)?;
        view.project(m.from.position, size)
    }

    /// The handle dragged and how the object was when the drag began (Blender leaves a grey copy of an arrow there).
    pub fn ghost(&self, view: &View, size: V2) -> Option<Handle> {
        let d = self.drag.as_ref()?;
        let Part::Axis(_) = d.part else { return None };
        if self.mode == Mode::Turn {
            return None;
        }
        let (line, shape) = self.outline(view, size, &d.from, d.part)?;
        Some(Handle { part: d.part, line, shape, held: false, front: Vec::new(), fade: 1.0, head: self.head(view, size, &d.from, d.part) })
    }

    pub fn let_go(&mut self) {
        self.drag = None;
    }

    /// Begins a transform from the keyboard: the object at `at`, the mouse at `mouse`.
    pub fn begin_modal(&mut self, mode: Mode, at: &Transform, mouse: V2) {
        self.drag = None;
        self.modal = Some(Modal { mode, axis: None, local: false, plane: false, typed: String::new(), from: *at, start: mouse });
    }

    /// Holds the keyboard transform to an axis, as Blender's: the world's first, the same key again the object's own,
    /// a third time free. (Sizing is always along the object's own axes.)
    /// The axis key `k` pressed (with Shift: `plane`, the plane across it): the world's axis, again the object's own, a
    /// third time none, as Blender's.
    pub fn modal_axis(&mut self, k: usize, plane: bool) {
        if let Some(m) = &mut self.modal {
            let same = m.axis == Some(k) && m.plane == plane;
            (m.axis, m.local) = match (same, m.local) {
                (true, false) if m.mode != Mode::Size => (Some(k), true),
                (true, _) => (None, false),
                _ => (Some(k), m.mode == Mode::Size),
            };
            m.plane = plane && m.axis.is_some();
        }
    }

    /// The middle button dragged from `from` to `mouse` during a keyboard transform: held to the world axis whose direction
    /// in the picture is nearest the drag's, as Blender's (from the first movement on).
    pub fn modal_pick(&mut self, view: &View, size: V2, from: V2, mouse: V2) {
        let Some(m) = &mut self.modal else { return };
        let drag = [mouse[0] - from[0], mouse[1] - from[1]];
        let length = drag[0].hypot(drag[1]);
        let Some(c) = view.project(m.from.position, size) else { return };
        if length == 0.0 {
            return;
        }
        let reach = Self::long(view, size, &m.from);
        let best = (0..3)
            .filter_map(|k| {
                let p = view.project(add(m.from.position, scale(AXES[k], reach)), size)?;
                let d = [p[0] - c[0], p[1] - c[1]];
                let l = d[0].hypot(d[1]);
                (l > 1e-3).then(|| (k, (d[0] * drag[0] + d[1] * drag[1]).abs() / (l * length)))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((k, _)) = best {
            (m.axis, m.local, m.plane) = (Some(k), false, false);
        }
    }

    /// A key typed into the keyboard transform's value: a digit, '.', '-' (the sign, flipped), or '\u{8}' (one back).
    pub fn modal_type(&mut self, c: char) {
        let Some(m) = &mut self.modal else { return };
        match c {
            '0'..='9' => m.typed.push(c),
            '.' if !m.typed.contains('.') => m.typed.push('.'),
            '-' => {
                if m.typed.starts_with('-') {
                    m.typed.remove(0);
                } else {
                    m.typed.insert(0, '-');
                }
            }
            '\u{8}' => {
                m.typed.pop();
            }
            _ => {}
        }
    }

    /// The direction a keyboard transform's axis `k` runs: the object's own (as it was when the transform began) or the
    /// world's.
    fn modal_way(m: &Modal, k: usize) -> V3 {
        if m.local {
            let r = rotation_matrix(m.from.rotation);
            [r[k], r[3 + k], r[6 + k]]
        } else {
            AXES[k]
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
        if let Ok(v) = m.typed.parse::<f32>() {
            match m.mode {
                Mode::Move => {
                    // Unheld, along the world's x: Blender's numeric input fills x first.
                    let way = match m.axis {
                        Some(k) if m.plane => Self::modal_way(m, (k + 1) % 3),
                        Some(k) => Self::modal_way(m, k),
                        None => AXES[0],
                    };
                    t.position = add(t.position, scale(way, v));
                }
                Mode::Turn => {
                    // Unheld, about the view's direction into the picture: Blender's R 90 (checked against Blender 4.4.3).
                    let way = m.axis.map_or(view.ahead(), |k| Self::modal_way(m, k));
                    t.rotation = rotation_angles(product(about(way, v.to_radians()), rotation_matrix(t.rotation)));
                }
                Mode::Size => {
                    for i in (0..3).filter(|&i| m.axis.is_none_or(|k| k == i)) {
                        t.scale[i] = (t.scale[i] * v).max(SMALLEST);
                    }
                }
            }
            return Some(t);
        }
        let c = view.project(t.position, size)?;
        match (m.mode, m.axis) {
            (Mode::Move, Some(k)) if m.plane => {
                let n = Self::modal_way(m, k);
                let (a, b) = (in_plane(view, size, &t, n, m.start)?, in_plane(view, size, &t, n, mouse)?);
                t.position = add(t.position, self.snap.offset(sub(b, a)));
            }
            (Mode::Move, Some(k)) => {
                let way = Self::modal_way(m, k);
                let (a, b) = (along(view, size, &t, way, m.start)?, along(view, size, &t, way, mouse)?);
                t.position = add(t.position, scale(way, self.snap.distance(b - a)));
            }
            (Mode::Move, None) => {
                let (a, b) = (in_plane(view, size, &t, view.ahead(), m.start)?, in_plane(view, size, &t, view.ahead(), mouse)?);
                t.position = add(t.position, self.snap.offset(sub(b, a)));
            }
            (Mode::Turn, axis) => {
                let angle = |p: V2| (p[1] - c[1]).atan2(p[0] - c[0]);
                let by = self.snap.angle(angle(mouse) - angle(m.start));
                // About the view's direction, or about the axis as it faces the view (a turn clockwise on screen stays one).
                let way = match axis.map(|k| Self::modal_way(m, k)) {
                    Some(w) if dot(w, view.ahead()) < 0.0 => scale(w, -1.0),
                    Some(w) => w,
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
                    t.scale[i] = (t.scale[i] * self.snap.factor(to / from)).max(SMALLEST);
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
                let (front, fade) = (self.front(view, part), self.fade(view, at, part));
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
            (Mode::Move, Part::Axis(k), Held::Along(a), Held::Along(b)) => {
                t.position = add(t.position, scale(AXES[k], self.snap.distance(b - a)))
            }
            (Mode::Move, _, Held::Point(a), Held::Point(b)) => t.position = add(t.position, self.snap.offset(sub(b, a))),
            (Mode::Turn, Part::Axis(k), Held::Along(a), Held::Along(b)) => {
                t.rotation = rotation_angles(product(about(AXES[k], self.snap.angle(b - a)), rotation_matrix(t.rotation)));
            }
            (Mode::Turn, Part::View, Held::Screen(a), Held::Screen(b)) => {
                let c = view.project(t.position, size)?;
                let angle = |p: V2| (p[1] - c[1]).atan2(p[0] - c[0]);
                // The picture's y goes down: a turn clockwise on screen is about the view's direction.
                t.rotation = rotation_angles(product(about(view.ahead(), self.snap.angle(angle(b) - angle(a))), rotation_matrix(t.rotation)));
            }
            (Mode::Size, Part::Axis(k), Held::Along(a), Held::Along(b)) => {
                if a.abs() < 1e-3 {
                    return None;
                }
                for i in (0..3).filter(|&i| all || i == k) {
                    t.scale[i] = (t.scale[i] * self.snap.factor(b / a)).max(SMALLEST);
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
                    let by = self.snap.factor(to / from);
                    for j in (0..3).filter(|&j| if all { true } else { j == i }) {
                        t.scale[j] = (d.from.scale[j] * by).max(SMALLEST);
                    }
                }
            }
            (Mode::Turn, Part::Ball, Held::Screen(a), Held::Screen(b)) => {
                // Blender's trackball: up and down about the view's right, sideways about its up, as one turn.
                let per_point = BALL_TURN * self.pixels_per_point.max(1.0);
                let phi = [(b[1] - a[1]) * per_point, (b[0] - a[0]) * per_point];
                let axis = add(scale(view.right(), phi[0]), scale(view.upward(), phi[1]));
                let angle = self.snap.angle(dot(axis, axis).sqrt());
                if angle > 1e-6 {
                    t.rotation = rotation_angles(product(about(scale(axis, 1.0 / angle), angle), rotation_matrix(t.rotation)));
                }
            }
            (Mode::Size, Part::View, Held::Screen(a), Held::Screen(b)) => {
                let c = view.project(t.position, size)?;
                let (from, to) = ((a[0] - c[0]).hypot(a[1] - c[1]), (b[0] - c[0]).hypot(b[1] - c[1]));
                if from < 1.0 {
                    return None;
                }
                t.scale = t.scale.map(|s| (s * self.snap.factor(to / from)).max(SMALLEST));
            }
            _ => return None,
        }
        Some(t)
    }

    /// The parts this mode has.
    fn parts(&self) -> Vec<Part> {
        let axes = (0..3).map(Part::Axis);
        match self.mode {
            Mode::Turn => axes.chain([Part::View, Part::Ball]).collect(),
            _ => axes.chain((0..3).map(Part::Plane)).chain([Part::View]).collect(),
        }
    }

    /// The handle under the mouse: one whose square or middle circle it is inside, else the nearest line or ring.
    fn under(&self, view: &View, size: V2, at: &Transform, mouse: V2) -> Option<Part> {
        let far = |part: Part| {
            let (line, shape) = self.outline(view, size, at, part)?;
            let front = self.front(view, part);
            let near = line
                .windows(2)
                .enumerate()
                .filter(|(i, _)| front.get(*i).copied().unwrap_or(true))
                .map(|(_, l)| off(mouse, l[0], l[1]))
                .min_by(f32::total_cmp)?;
            let into = match shape {
                Shape::Square => inside(mouse, &line),
                Shape::Circle => inside(mouse, &line[..line.len() - 1]),
                Shape::Ball => false,
                Shape::Annulus => {
                    let c = centre(&line);
                    let inner: Vec<V2> = line.iter().map(|p| [c[0] + (p[0] - c[0]) * ANNULUS_INNER, c[1] + (p[1] - c[1]) * ANNULUS_INNER]).collect();
                    inside(mouse, &inner[..inner.len() - 1])
                }
                _ => false,
            };
            // Inside one takes it before any line that passes there (every arrow starts in the middle). The trackball
            // is taken only where nothing else is (Blender's, selected in the background).
            if shape == Shape::Ball {
                return inside(mouse, &line[..line.len() - 1]).then_some((REACH - 0.5, part));
            }
            Some((if into { -1.0 } else { near }, part))
        };
        // Only one a drag can follow from here (a ring seen edge on is drawn, as Blender's, but not taken).
        self.parts()
            .into_iter()
            .filter(|&part| self.hold(view, size, at, part, mouse).is_some())
            .filter_map(far)
            .filter(|f| f.0 < REACH)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|f| f.1)
    }

    /// For an axis ring: whether each of its pieces lies on the half toward the eye (the plane through the object across
    /// the line of sight cuts the sphere the rings lie on). Empty for the other handles.
    fn front(&self, view: &View, part: Part) -> Vec<bool> {
        let (Mode::Turn, Part::Axis(k)) = (self.mode, part) else { return Vec::new() };
        let toward = scale(view.ahead(), -1.0);
        let (u, v) = (AXES[(k + 1) % 3], AXES[(k + 2) % 3]);
        (0..SIDES)
            .map(|i| {
                let (sin, cos) = ((i as f32 + 0.5) / SIDES as f32 * std::f32::consts::TAU).sin_cos();
                dot(add(scale(u, cos), scale(v, sin)), toward) * RING >= -CLIP_BIAS
            })
            .collect()
    }

    /// How much a handle shows, as Blender's (by the view's direction): an axis fades out as it turns end on, a plane
    /// as it turns edge on, in AXIS_FADE / PLANE_FADE; rings and the middle always show. 0: hidden (and not taken).
    fn fade(&self, view: &View, at: &Transform, part: Part) -> f32 {
        let ahead = view.ahead();
        let (x, [lo, hi]) = match (self.mode, part) {
            (Mode::Turn, _) | (_, Part::View) | (_, Part::Ball) => return 1.0,
            (_, Part::Axis(k)) => (1.0 - dot(self.way(at, k), ahead).abs(), AXIS_FADE),
            (_, Part::Plane(n)) => (dot(self.way(at, n), ahead).abs(), PLANE_FADE),
        };
        ((x - lo) / (hi - lo)).clamp(0.0, 1.0)
    }

    /// While a ring is dragged, the angle turned so far as Blender shows it: a wedge in the ring's plane from where the
    /// drag took hold to where the mouse is now (its points in the picture, the middle first), and its axis.
    pub fn wedge(&self, view: &View, size: V2, mouse: V2) -> Option<(Vec<V2>, usize)> {
        let d = self.drag.as_ref()?;
        let (Mode::Turn, Part::Axis(k), Held::Along(a)) = (self.mode, d.part, d.held) else { return None };
        let Held::Along(b) = self.hold(view, size, &d.from, d.part, mouse)? else { return None };
        let p = d.from.position;
        let r = RING * Self::long(view, size, &d.from);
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

    /// An axis's head as its outline in the picture: Blender's cone beyond the end of a moving arrow, its cube just beyond
    /// the end of a sizing line (turned with the object).
    fn head(&self, view: &View, size: V2, at: &Transform, part: Part) -> Vec<V2> {
        let (Mode::Move | Mode::Size, Part::Axis(k)) = (self.mode, part) else { return Vec::new() };
        let long = Self::long(view, size, at);
        let way = self.way(at, k);
        let end = add(at.position, scale(way, STEM[1] * long));
        let corners: Vec<V3> = if self.mode == Mode::Move {
            let [length, radius] = CONE.map(|c| c * long);
            let a = normal(cross(way, if way[0].abs() < 0.9 { AXES[0] } else { AXES[1] }));
            let b = cross(way, a);
            let rim = (0..CONE_SIDES).map(|i| {
                let (sin, cos) = (i as f32 / CONE_SIDES as f32 * std::f32::consts::TAU).sin_cos();
                add(end, add(scale(a, radius * cos), scale(b, radius * sin)))
            });
            rim.chain([add(end, scale(way, length))]).collect()
        } else {
            let h = CUBE * long;
            let c = add(end, scale(way, h));
            let axes = [self.way(at, 0), self.way(at, 1), self.way(at, 2)];
            (0..8)
                .map(|i| {
                    let s = |b: usize| if i >> b & 1 == 1 { h } else { -h };
                    add(c, add(scale(axes[0], s(0)), add(scale(axes[1], s(1)), scale(axes[2], s(2)))))
                })
                .collect()
        };
        corners.iter().map(|&q| view.project(q, size)).collect::<Option<Vec<V2>>>().map(hull).unwrap_or_default()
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

    /// A gizmo unit in the world at the object (UNIT points in a picture of `size`).
    fn long(view: &View, size: V2, at: &Transform) -> f32 {
        dot(sub(at.position, view.eye), view.ahead()) * view.up * 2.0 * UNIT / size[1].max(1.0)
    }

    /// A handle's points in the picture and how it is drawn (None where it is hidden).
    fn outline(&self, view: &View, size: V2, at: &Transform, part: Part) -> Option<(Vec<V2>, Shape)> {
        let p = at.position;
        let long = Self::long(view, size, at);
        if self.fade(view, at, part) <= 0.0 {
            return None;
        }
        match (self.mode, part) {
            (Mode::Turn, Part::Axis(k)) => {
                let (u, v) = (AXES[(k + 1) % 3], AXES[(k + 2) % 3]);
                Some((ring(view, size, p, u, v, RING * long)?, Shape::Ring))
            }
            (_, Part::Axis(k)) => {
                let way = self.way(at, k);
                let shape = if self.mode == Mode::Size { Shape::Cube } else { Shape::Arrow };
                let [from, to] = STEM.map(|s| view.project(add(p, scale(way, s * long)), size));
                Some((vec![from?, to?], shape))
            }
            (_, Part::Plane(n)) => {
                let (u, v) = (self.way(at, (n + 1) % 3), self.way(at, (n + 2) % 3));
                let [a, b] = SQUARE.map(|s| s * long);
                let corner = |x: f32, y: f32| view.project(add(p, add(scale(u, x), scale(v, y))), size);
                Some((vec![corner(a, a)?, corner(b, a)?, corner(b, b)?, corner(a, b)?], Shape::Square))
            }
            (_, Part::Ball) => {
                let c = view.project(p, size)?;
                let r = RING * UNIT;
                let point = |i: usize| {
                    let (sin, cos) = (i as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
                    [c[0] + r * cos, c[1] + r * sin]
                };
                Some(((0..=SIDES).map(point).collect(), Shape::Ball))
            }
            (mode, Part::View) => {
                let c = view.project(p, size)?;
                let (r, shape) = match mode {
                    Mode::Move => (MIDDLE, Shape::Circle),
                    Mode::Turn => (OUTER, Shape::Ring),
                    Mode::Size => (OUTER, Shape::Annulus),
                };
                let r = r * UNIT;
                let point = |i: usize| {
                    let (sin, cos) = (i as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
                    [c[0] + r * cos, c[1] + r * sin]
                };
                Some(((0..=SIDES).map(point).collect(), shape))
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
            (_, Part::View | Part::Ball) => Some(Held::Screen(mouse)),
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

/// The middle of a closed outline.
fn centre(line: &[V2]) -> V2 {
    let n = line.len().max(1) as f32;
    line.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n])
}

/// The convex hull of points in the picture.
pub fn hull(mut p: Vec<V2>) -> Vec<V2> {
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let turn = |o: V2, a: V2, b: V2| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut out: Vec<V2> = Vec::new();
    for pass in 0..2 {
        let start = out.len();
        let order: Vec<V2> = if pass == 0 { p.clone() } else { p.iter().rev().copied().collect() };
        for q in order {
            while out.len() >= start + 2 && turn(out[out.len() - 2], out[out.len() - 1], q) <= 0.0 {
                out.pop();
            }
            out.push(q);
        }
        out.pop();
    }
    out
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
}
