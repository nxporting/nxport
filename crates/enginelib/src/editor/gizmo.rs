// The handles of the selected object: three arrows, a drag of which moves it along one; three rings, which turn it about the
// same; or three arrows of its own, which size it.

use super::backend::{rotation_angles, rotation_matrix, Transform, View};

type V3 = [f32; 3];
type V2 = [f32; 2];

/// How long an arrow is in the picture (of its height), and how near the mouse takes hold of one (pixels).
const LENGTH: f32 = 0.15;
const REACH: f32 = 9.0;
/// An arrow seen nearly end on can't be dragged, nor a ring from the side: how much of it must be across the view.
const ACROSS: f32 = 0.1;
/// The sides of a ring.
const SIDES: usize = 48;
const SMALLEST: f32 = 0.01;

pub const AXES: [V3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// What the handles do.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Mode {
    #[default]
    Move,
    Turn,
    Size,
}

/// A handle that is dragged: which, how the object was, and where the mouse took hold of it (along the arrow, or the angle).
struct Drag {
    axis: usize,
    from: Transform,
    held: f32,
}

#[derive(Default)]
pub struct Gizmo {
    pub mode: Mode,
    drag: Option<Drag>,
}

/// A handle in the picture: the points of its line, and whether the mouse is on it (or drags it).
pub struct Handle {
    pub line: Vec<V2>,
    pub held: bool,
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

    /// The handles of an object at `at` in a picture of `size`, with the mouse at `mouse`.
    pub fn handles(&self, view: &View, size: V2, at: &Transform, mouse: V2) -> [Option<Handle>; 3] {
        let on = match &self.drag {
            Some(d) => Some(d.axis),
            None => self.under(view, size, at, mouse),
        };
        [0, 1, 2].map(|k| Some(Handle { line: self.line(view, size, at, k)?, held: on == Some(k) }))
    }

    /// The mouse was pressed. Returns whether it takes hold of a handle.
    pub fn press(&mut self, view: &View, size: V2, at: &Transform, mouse: V2) -> bool {
        self.drag = self.under(view, size, at, mouse).and_then(|axis| {
            Some(Drag { axis, from: *at, held: self.value(view, size, at, axis, mouse)? })
        });
        self.drag.is_some()
    }

    /// How the object is now that the mouse is there; with `all`, sized alike every way.
    pub fn apply(&self, view: &View, size: V2, mouse: V2, all: bool) -> Option<Transform> {
        let d = self.drag.as_ref()?;
        let (mut t, k) = (d.from, d.axis);
        let now = self.value(view, size, &d.from, k, mouse)?;
        match self.mode {
            Mode::Move => t.position = add(t.position, scale(AXES[k], now - d.held)),
            Mode::Turn => t.rotation = rotation_angles(product(turn(k, now - d.held), rotation_matrix(t.rotation))),
            Mode::Size if d.held.abs() < 1e-3 => return None,
            Mode::Size => {
                let by = now / d.held;
                for i in (0..3).filter(|&i| all || i == k) {
                    t.scale[i] = (t.scale[i] * by).max(SMALLEST);
                }
            }
        }
        Some(t)
    }

    /// The handle under the mouse: the nearest.
    fn under(&self, view: &View, size: V2, at: &Transform, mouse: V2) -> Option<usize> {
        let far = |k| {
            let line = self.line(view, size, at, k)?;
            line.windows(2).map(|l| off(mouse, l[0], l[1])).min_by(f32::total_cmp).map(|f| (f, k))
        };
        (0..3).filter_map(far).filter(|f| f.0 < REACH).min_by(|a, b| a.0.total_cmp(&b.0)).map(|f| f.1)
    }

    /// The way a handle goes.
    fn way(&self, at: &Transform, axis: usize) -> V3 {
        match self.mode {
            Mode::Size => {
                let m = rotation_matrix(at.rotation);
                [m[axis], m[3 + axis], m[6 + axis]]
            }
            _ => AXES[axis],
        }
    }

    /// A handle's line in the picture.
    fn line(&self, view: &View, size: V2, at: &Transform, axis: usize) -> Option<Vec<V2>> {
        let (p, way) = (at.position, self.way(at, axis));
        let long = dot(sub(p, view.eye), view.ahead()) * view.up * 2.0 * LENGTH;
        let facing = dot(way, normal(sub(p, view.eye)));
        if self.mode == Mode::Turn {
            if facing.abs() < ACROSS {
                return None;
            }
            let (u, v) = (AXES[(axis + 1) % 3], AXES[(axis + 2) % 3]);
            let point = |i: usize| {
                let (sin, cos) = (i as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
                view.project(add(p, add(scale(u, long * cos), scale(v, long * sin))), size)
            };
            return (0..=SIDES).map(point).collect();
        }
        if 1.0 - facing * facing < ACROSS * ACROSS {
            return None;
        }
        Some(vec![view.project(p, size)?, view.project(add(p, scale(way, long)), size)?])
    }

    /// Where on a handle the mouse is: how far along its arrow, or at what angle of its ring.
    fn value(&self, view: &View, size: V2, at: &Transform, axis: usize, mouse: V2) -> Option<f32> {
        let (ray, way, between) = (view.ray(mouse, size), self.way(at, axis), sub(at.position, view.eye));
        let (rr, rw) = (dot(ray, ray), dot(ray, way));
        if self.mode == Mode::Turn {
            if rw * rw < ACROSS * ACROSS * rr * 0.1 {
                return None;
            }
            let there = sub(scale(ray, dot(between, way) / rw), between);
            return Some(dot(there, AXES[(axis + 2) % 3]).atan2(dot(there, AXES[(axis + 1) % 3])));
        }
        let apart = rr - rw * rw;
        if apart < ACROSS * ACROSS * rr * 0.1 {
            return None;
        }
        Some((rw * dot(ray, between) - rr * dot(way, between)) / apart)
    }
}

/// The matrix (by rows) that turns by an angle about an axis.
fn turn(axis: usize, by: f32) -> [f32; 9] {
    let (sin, cos) = by.sin_cos();
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut m = [0.0; 9];
    m[axis * 4] = 1.0;
    (m[u * 4], m[v * 4]) = (cos, cos);
    (m[u * 3 + v], m[v * 3 + u]) = (-sin, sin);
    m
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
        assert!(g.press(&v, SIZE, &AT, pixel([0.5, 0.0, 0.0])));
        assert!(near(g.apply(&v, SIZE, pixel([0.5, 0.0, 0.0]), false).unwrap().position, [0.0; 3]), "it does not jump");
        let to = pixel([3.0, 0.0, 0.0]);
        let p = g.apply(&v, SIZE, to, false).unwrap().position;
        assert!(near(p, [2.5, 0.0, 0.0]), "{p:?}");
        assert!(g.line(&v, SIZE, &AT, 2).is_none(), "end on");
    }

    #[test]
    fn a_drag_turns_about_its_ring() {
        let (v, mut g) = (view(), Gizmo { mode: Mode::Turn, drag: None });
        let r = 10.0 * 0.5 * 2.0 * LENGTH;
        assert!(g.press(&v, SIZE, &AT, pixel([r, 0.0, 0.0])));
        let t = g.apply(&v, SIZE, pixel([0.0, r, 0.0]), false).unwrap();
        assert!(near(t.rotation, [0.0, 0.0, std::f32::consts::FRAC_PI_2]), "{:?}", t.rotation);
        assert!(g.line(&v, SIZE, &AT, 0).is_none(), "from the side");
    }

    #[test]
    fn a_drag_sizes_the_way_it_goes() {
        let (v, mut g) = (view(), Gizmo { mode: Mode::Size, drag: None });
        assert!(g.press(&v, SIZE, &AT, pixel([1.0, 0.0, 0.0])));
        assert!(near(g.apply(&v, SIZE, pixel([2.0, 0.0, 0.0]), false).unwrap().scale, [2.0, 1.0, 1.0]));
        assert!(near(g.apply(&v, SIZE, pixel([2.0, 0.0, 0.0]), true).unwrap().scale, [2.0, 2.0, 2.0]));
        assert!(g.apply(&v, SIZE, pixel([-5.0, 0.0, 0.0]), false).unwrap().scale[0] > 0.0);
    }
}
