// How the handles look.

use super::*;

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

    /// The parts this mode has.
    pub(super) fn parts(&self) -> Vec<Part> {
        let axes = (0..3).map(Part::Axis);
        match self.mode {
            Mode::Turn => axes.chain([Part::View, Part::Ball]).collect(),
            _ => axes.chain((0..3).map(Part::Plane)).chain([Part::View]).collect(),
        }
    }

    /// For an axis ring: whether each of its pieces lies on the half toward the eye (the plane through the object across
    /// the line of sight cuts the sphere the rings lie on). Empty for the other handles.
    pub(super) fn front(&self, view: &View, part: Part) -> Vec<bool> {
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
    pub(super) fn fade(&self, view: &View, at: &Transform, part: Part) -> f32 {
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
    pub(super) fn head(&self, view: &View, size: V2, at: &Transform, part: Part) -> Vec<V2> {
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

    /// A handle's points in the picture and how it is drawn (None where it is hidden).
    pub(super) fn outline(&self, view: &View, size: V2, at: &Transform, part: Part) -> Option<(Vec<V2>, Shape)> {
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
}

/// A ring about `p` in the plane of `u` and `v`, of radius `r`, in the picture.
pub(super) fn ring(view: &View, size: V2, p: V3, u: V3, v: V3, r: f32) -> Option<Vec<V2>> {
    let point = |i: usize| {
        let (sin, cos) = (i as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
        view.project(add(p, add(scale(u, r * cos), scale(v, r * sin))), size)
    };
    (0..=SIDES).map(point).collect()
}

/// The middle of a closed outline.
pub(super) fn centre(line: &[V2]) -> V2 {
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
