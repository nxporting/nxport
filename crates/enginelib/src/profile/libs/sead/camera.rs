// A sead camera and its projection as one: how a picture is seen.

/// How the game's picture is seen: from where, the view's axes (right, up, back; by rows), the tangent of half its field of
/// view up and down, and its aspect.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: [f32; 3],
    pub axes: [f32; 9],
    pub up: f32,
    pub aspect: f32,
}

impl View {
    /// As a sead camera sees: its view matrix (3x4 by rows, the world to the view), where it is, and its projection's
    /// field of view up and down (radians) and aspect.
    pub fn of_camera(matrix: &[f32; 12], eye: [f32; 3], fovy: f32, aspect: f32) -> Option<View> {
        let axes = [0, 1, 2, 4, 5, 6, 8, 9, 10].map(|k| matrix[k]);
        let up = (fovy / 2.0).tan();
        (up > 0.0 && aspect > 0.0 && axes.iter().chain(&eye).all(|v| v.is_finite())).then_some(View { eye, axes, up, aspect })
    }

    fn axis(&self, k: usize) -> [f32; 3] {
        [self.axes[k * 3], self.axes[k * 3 + 1], self.axes[k * 3 + 2]]
    }

    pub fn right(&self) -> [f32; 3] {
        self.axis(0)
    }

    pub fn upward(&self) -> [f32; 3] {
        self.axis(1)
    }

    pub fn ahead(&self) -> [f32; 3] {
        self.axis(2).map(|v| -v)
    }

    /// The way from the eye through a place (x right, y down) in a picture of `size`; a metre ahead for each of its length.
    pub fn ray(&self, [x, y]: [f32; 2], [w, h]: [f32; 2]) -> [f32; 3] {
        let (right, up) = ((x / w * 2.0 - 1.0) * self.up * self.aspect, (1.0 - y / h * 2.0) * self.up);
        let (r, u, a) = (self.axis(0), self.axis(1), self.ahead());
        [0, 1, 2].map(|k| right * r[k] + up * u[k] + a[k])
    }

    /// How far ahead of the eye a place in the world is (negative behind it).
    pub fn distance_ahead(&self, at: [f32; 3]) -> f32 {
        let a = self.ahead();
        (0..3).map(|k| a[k] * (at[k] - self.eye[k])).sum()
    }

    /// Where a place in the world is in a picture of `size`; None behind the eye.
    pub fn project(&self, at: [f32; 3], [w, h]: [f32; 2]) -> Option<[f32; 2]> {
        let d = [0, 1, 2].map(|k| at[k] - self.eye[k]);
        let on = |a: [f32; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        let away = on(self.ahead());
        // (Also a point that is not a number: no place in the picture.)
        if !(away >= 0.1) {
            return None;
        }
        let (x, y) = (on(self.axis(0)) / (away * self.up * self.aspect), on(self.axis(1)) / (away * self.up));
        let p = [(x + 1.0) / 2.0 * w, (1.0 - y) / 2.0 * h];
        p.iter().all(|v| v.is_finite()).then_some(p)
    }
}
