// sead::LookAtCamera: a camera by where it is, where it looks and which way is up. With its projection it is how a picture
// is seen (View).

use crate::guest::memory::{read_f32, read_u64, readable_exec};
use crate::profile::given::Given;
use crate::profile::libs::sead::projection::PerspectiveProjection;

/// A sead::LookAtCamera.
#[derive(Clone, Copy)]
pub struct LookAtCamera(pub u64);

impl LookAtCamera {
    // Members.

    fn floats<const N: usize>(&self, at: u64) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for (k, v) in out.iter_mut().enumerate() {
            *v = read_f32(self.0 + at + 4 * k as u64)?;
        }
        Some(out)
    }

    /// Its matrix, 3x4 by rows: the world to the view.
    pub fn matrix(&self) -> Option<[f32; 12]> {
        self.floats(AT.get()?.matrix)
    }

    /// Where it is.
    pub fn eye(&self) -> Option<[f32; 3]> {
        self.floats(AT.get()?.eye)
    }

    /// Where it looks.
    pub fn target(&self) -> Option<[f32; 3]> {
        self.floats(AT.get()?.eye + 12)
    }

    /// Which way is up.
    pub fn up(&self) -> Option<[f32; 3]> {
        self.floats(AT.get()?.eye + 24)
    }

    // Methods.

    /// Makes its matrix of the rest, by its own method.
    /// # Safety
    /// It is a live camera, or a copy of one's bytes.
    pub unsafe fn update_matrix(&self) {
        let Some(at) = AT.get() else { return };
        if let Some(method) = read_u64(self.0).and_then(|v| read_u64(v + at.method_matrix)).filter(|&m| readable_exec(m as usize)) {
            crate::guest::call(method as usize, &[self.0, self.0 + at.matrix]);
        }
    }

    /// Goes where `other` is.
    /// # Safety
    /// Both are live cameras, between two frames.
    pub unsafe fn take(&self, other: LookAtCamera) {
        let Some(at) = AT.get() else { return };
        for what in &at.place {
            std::ptr::copy_nonoverlapping((other.0 + what.start) as *const u8, (self.0 + what.start) as *mut u8, (what.end - what.start) as usize);
        }
        self.update_matrix();
    }
}

/// Where a version keeps its members.
pub struct At {
    pub matrix: u64,
    /// Where it is; then where it looks and which way is up.
    pub eye: u64,
    /// Those as floats, and as doubles.
    pub place: [std::ops::Range<u64>; 2],
    /// The method that makes the matrix (3x4 by rows) of them: (camera, matrix out).
    pub method_matrix: u64,
}

pub static AT: Given<At> = Given::new();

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
    /// How `camera` sees through `projection`.
    pub fn of(camera: LookAtCamera, projection: PerspectiveProjection) -> Option<View> {
        let (matrix, eye) = (camera.matrix()?, camera.eye()?);
        let (fovy, aspect) = (read_f32(projection.fovy()? as u64)?, read_f32(projection.aspect()? as u64)?);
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
