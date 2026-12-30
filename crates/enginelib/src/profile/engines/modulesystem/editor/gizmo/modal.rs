// Transforms from the keyboard: G and R, an axis or a plane, a typed value.

use super::*;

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
    pub(super) from: Transform,
    pub(super) start: V2,
}

impl Gizmo {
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
    pub(super) fn modal_way(m: &Modal, k: usize) -> V3 {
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
}
