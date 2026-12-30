// The handles of the selected object, as Blender's transform gizmo has them. Moving: an arrow along each axis, a square
// in each plane between two axes (moves in that plane), and a circle in the middle (moves in the view's plane). Turning:
// a ring about each axis and an outer ring about the view's direction. Sizing: a line with a cube along each of the
// object's own axes, a square in each plane between two (sizes those two), and the middle circle (sizes every way).

mod math;
mod modal;
mod shapes;
mod snap;
#[cfg(test)]
mod tests;

use crate::profile::libs::sead::gfx::camera::View;
use crate::profile::libs::sead::math::transform::{mul33, rotation_angles, rotation_matrix, Transform};
use crate::profile::libs::sead::math::vector::{add, cross, dot, hull_2d, normalize, scale, sub};

use self::math::*;
pub use self::modal::Modal;
pub use self::shapes::Shape;
use self::shapes::*;
pub use self::snap::Snap;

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

#[derive(Default)]
pub struct Gizmo {
    pub mode: Mode,
    pub snap: Snap,
    /// The display's pixels per point (the picture's coordinates are points), for what Blender measures in pixels.
    pub pixels_per_point: f32,
    drag: Option<Drag>,
    pub modal: Option<Modal>,
}

impl Gizmo {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn let_go(&mut self) {
        self.drag = None;
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.drag.is_none() {
            self.mode = mode;
        }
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
                t.rotation = rotation_angles(mul33(&about(AXES[k], self.snap.angle(b - a)), &rotation_matrix(t.rotation)));
            }
            (Mode::Turn, Part::View, Held::Screen(a), Held::Screen(b)) => {
                let c = view.project(t.position, size)?;
                let angle = |p: V2| (p[1] - c[1]).atan2(p[0] - c[0]);
                // The picture's y goes down: a turn clockwise on screen is about the view's direction.
                t.rotation = rotation_angles(mul33(&about(view.ahead(), self.snap.angle(angle(b) - angle(a))), &rotation_matrix(t.rotation)));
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
                    t.rotation = rotation_angles(mul33(&about(scale(axis, 1.0 / angle), angle), &rotation_matrix(t.rotation)));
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
