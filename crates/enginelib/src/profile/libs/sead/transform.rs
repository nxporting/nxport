// Places in the world as the games keep them: position, rotation and scale, 3x4 matrices by rows, and quaternions.

/// Where an object is: its position, its rotation (radians about x, then y, then z) and its scale.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Transform {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}

/// The placement that leaves things where they are.
pub const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// A 3x4 matrix of guest memory (by rows), if finite.
pub fn read34(at: u64) -> Option<[f32; 12]> {
    let mut m = [0.0f32; 12];
    for (k, v) in m.iter_mut().enumerate() {
        *v = crate::guest::memory::read_f32(at + 4 * k as u64)?;
    }
    m.iter().all(|v| v.is_finite()).then_some(m)
}

/// a * b, 3x4 affine by rows.
pub fn mul34(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] {
    std::array::from_fn(|i| {
        let (r, c) = (i / 4, i % 4);
        (0..3).map(|k| a[r * 4 + k] * b[k * 4 + c]).sum::<f32>() + if c == 3 { a[r * 4 + 3] } else { 0.0 }
    })
}

/// The inverse of a 3x4 affine matrix (None if singular).
pub fn inverse34(m: &[f32; 12]) -> Option<[f32; 12]> {
    let a = [m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]];
    let det = a[0] * (a[4] * a[8] - a[5] * a[7]) - a[1] * (a[3] * a[8] - a[5] * a[6]) + a[2] * (a[3] * a[7] - a[4] * a[6]);
    if det.abs() < f32::EPSILON {
        return None;
    }
    let inv = [
        (a[4] * a[8] - a[5] * a[7]) / det,
        (a[2] * a[7] - a[1] * a[8]) / det,
        (a[1] * a[5] - a[2] * a[4]) / det,
        (a[5] * a[6] - a[3] * a[8]) / det,
        (a[0] * a[8] - a[2] * a[6]) / det,
        (a[2] * a[3] - a[0] * a[5]) / det,
        (a[3] * a[7] - a[4] * a[6]) / det,
        (a[1] * a[6] - a[0] * a[7]) / det,
        (a[0] * a[4] - a[1] * a[3]) / det,
    ];
    let t = [m[3], m[7], m[11]];
    let it: [f32; 3] = std::array::from_fn(|r| -(0..3).map(|k| inv[r * 3 + k] * t[k]).sum::<f32>());
    Some([inv[0], inv[1], inv[2], it[0], inv[3], inv[4], inv[5], it[1], inv[6], inv[7], inv[8], it[2]])
}

/// A transform as a 3x4 matrix by rows (rotation times scale per axis, then the position).
pub fn matrix_of(t: &Transform) -> [f32; 12] {
    let r = rotation_matrix(t.rotation);
    std::array::from_fn(|i| {
        let (row, c) = (i / 4, i % 4);
        if c == 3 { t.position[row] } else { r[row * 3 + c] * t.scale[c] }
    })
}

/// A 3x4 matrix as a transform (scale from the columns' lengths).
pub fn transform_of(m: &[f32; 12]) -> Transform {
    let scale: [f32; 3] = std::array::from_fn(|c| (0..3).map(|r| m[r * 4 + c] * m[r * 4 + c]).sum::<f32>().sqrt());
    let rot: [f32; 9] = std::array::from_fn(|i| m[(i / 3) * 4 + i % 3] / scale[i % 3].max(f32::MIN_POSITIVE));
    Transform { position: [m[3], m[7], m[11]], rotation: rotation_angles(rot), scale }
}

/// a * b, rotations by rows.
pub fn mul33(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
    std::array::from_fn(|k| (0..3).map(|j| a[k / 3 * 3 + j] * b[j * 3 + k % 3]).sum())
}

pub fn transposed33(a: &[f32; 9]) -> [f32; 9] {
    std::array::from_fn(|k| a[k % 3 * 3 + k / 3])
}

/// m * v.
pub fn turn(m: &[f32; 9], v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|k| (0..3).map(|j| m[k * 3 + j] * v[j]).sum())
}

impl Transform {
    /// This place in the world, as seen from something placed at `placed` (a 3x4 matrix, by rows). None if that scales.
    pub fn relative_to(&self, placed: &[f32; 12]) -> Option<Transform> {
        if *placed == IDENTITY {
            return Some(*self);
        }
        let axis = |c: usize| [placed[c], placed[4 + c], placed[8 + c]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        for a in 0..3 {
            for b in a..3 {
                if (dot(axis(a), axis(b)) - if a == b { 1.0 } else { 0.0 }).abs() > 1e-3 {
                    return None;
                }
            }
        }
        let from = [0, 1, 2].map(|r| self.position[r] - placed[r * 4 + 3]);
        let turned = rotation_matrix(self.rotation);
        let mut local = [0.0; 9];
        for r in 0..3 {
            for c in 0..3 {
                local[r * 3 + c] = dot(axis(r), [turned[c], turned[3 + c], turned[6 + c]]);
            }
        }
        Some(Transform {
            position: [0, 1, 2].map(|r| dot(axis(r), from)),
            rotation: rotation_angles(local),
            scale: self.scale,
        })
    }
}

impl Transform {
    /// This place of something placed at `placed` (a 3x4 matrix, by rows), in the world; what `relative_to` undoes.
    pub fn in_world(&self, placed: &[f32; 12]) -> Transform {
        if *placed == IDENTITY {
            return *self;
        }
        let local = rotation_matrix(self.rotation);
        let mut turned = [0.0; 9];
        for r in 0..3 {
            for c in 0..3 {
                turned[r * 3 + c] = (0..3).map(|k| placed[r * 4 + k] * local[k * 3 + c]).sum();
            }
        }
        Transform { position: placed_at(placed, self.position), rotation: rotation_angles(turned), scale: self.scale }
    }
}

/// Where a place `p` in a map file placed at `placed` (a 3x4 matrix, by rows) is in the world.
pub fn placed_at(placed: &[f32; 12], p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| (0..3).map(|c| placed[r * 4 + c] * p[c]).sum::<f32>() + placed[r * 4 + 3])
}

/// The rotation matrix (by rows) the game makes from a map entry's angles: z * y * x.
pub fn rotation_matrix([x, y, z]: [f32; 3]) -> [f32; 9] {
    let ((sx, cx), (sy, cy), (sz, cz)) = (x.sin_cos(), y.sin_cos(), z.sin_cos());
    [
        cy * cz, sx * sy * cz - cx * sz, cx * sy * cz + sx * sz,
        cy * sz, sx * sy * sz + cx * cz, cx * sy * sz - sx * cz,
        -sy, sx * cy, cx * cy,
    ]
}

/// The angles of a rotation matrix.
pub fn rotation_angles(m: [f32; 9]) -> [f32; 3] {
    let y = (-m[6]).clamp(-1.0, 1.0).asin();
    if m[6].abs() > 0.99999 {
        // y is a right angle: x and z turn about the same axis.
        return [(-m[5]).atan2(m[4]), y, 0.0];
    }
    [m[7].atan2(m[8]), y, m[3].atan2(m[0])]
}

/// The quaternion (x, y, z, w) of a rotation matrix by rows.
pub fn quaternion(m: &[f32; 9]) -> [f32; 4] {
    let trace = m[0] + m[4] + m[8];
    if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(m[7] - m[5]) / s, (m[2] - m[6]) / s, (m[3] - m[1]) / s, 0.25 * s]
    } else if m[0] > m[4] && m[0] > m[8] {
        let s = (1.0 + m[0] - m[4] - m[8]).sqrt() * 2.0;
        [0.25 * s, (m[1] + m[3]) / s, (m[2] + m[6]) / s, (m[7] - m[5]) / s]
    } else if m[4] > m[8] {
        let s = (1.0 + m[4] - m[0] - m[8]).sqrt() * 2.0;
        [(m[1] + m[3]) / s, 0.25 * s, (m[5] + m[7]) / s, (m[2] - m[6]) / s]
    } else {
        let s = (1.0 + m[8] - m[0] - m[4]).sqrt() * 2.0;
        [(m[2] + m[6]) / s, (m[5] + m[7]) / s, 0.25 * s, (m[3] - m[1]) / s]
    }
}

/// a * b for quaternions (x, y, z, w).
pub fn quaternion_product(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// A 3x4 matrix by rows of a rotation (row-major 3x3) and a translation.
pub fn affine(rot: [f32; 9], pos: [f32; 3]) -> [f32; 12] {
    std::array::from_fn(|k| if k % 4 == 3 { pos[k / 4] } else { rot[k / 4 * 3 + k % 4] })
}

/// An instance's transform as a matrix: scale, then the rotation (quaternion x, y, z, w), then the translation.
pub fn instance_matrix(q: [f32; 4], t: [f32; 3], s: [f32; 3]) -> [f32; 12] {
    let [x, y, z, w] = q;
    let r = [
        1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w),
        2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w),
        2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y),
    ];
    std::array::from_fn(|k| if k % 4 == 3 { t[k / 4] } else { r[k / 4 * 3 + k % 4] * s[k % 4] })
}

pub fn apply34(m: &[f32; 12], p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r * 4] * p[0] + m[r * 4 + 1] * p[1] + m[r * 4 + 2] * p[2] + m[r * 4 + 3])
}

/// The view volume's side planes (and the camera's front) in view space: rows of the projection that a point must be
/// on the inner side of (clip x, y within w, w ahead).
pub fn frustum(view: &[f32; 12], projection: &[f32; 16]) -> ([[f32; 4]; 5], [f32; 12]) {
    let row = |r: usize| -> [f32; 4] { std::array::from_fn(|c| projection[r * 4 + c]) };
    let (x, y, w) = (row(0), row(1), row(3));
    let add = |a: [f32; 4], b: [f32; 4], s: f32| -> [f32; 4] { std::array::from_fn(|c| a[c] * s + b[c]) };
    ([add(x, w, 1.0), add(x, w, -1.0), add(y, w, 1.0), add(y, w, -1.0), w], *view)
}

/// Whether a sphere (world center and radius) is not wholly outside the view volume.
pub fn in_view(planes: &([[f32; 4]; 5], [f32; 12]), center: [f32; 3], radius: f32) -> bool {
    let v = apply34(&planes.1, center);
    planes.0.iter().all(|p| {
        let length = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        p[0] * v[0] + p[1] * v[1] + p[2] * v[2] + p[3] >= -radius * length
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_volume_holds_what_is_ahead() {
        // A camera at the origin looking down -z, 90 degrees wide and high.
        let view = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let projection = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, -0.2, 0.0, 0.0, -1.0, 0.0];
        let planes = frustum(&view, &projection);
        for center in [[0.0, 0.0, -10.0], [9.0, 0.0, -10.0], [-9.0, 0.0, -10.0], [0.0, 9.0, -10.0], [0.0, -9.0, -10.0], [10.5, 0.0, -10.0]] {
            assert!(in_view(&planes, center, 1.0), "{center:?}");
        }
        for center in [[0.0, 0.0, 10.0], [15.0, 0.0, -10.0], [-15.0, 0.0, -10.0], [0.0, 15.0, -10.0], [0.0, -15.0, -10.0]] {
            assert!(!in_view(&planes, center, 1.0), "{center:?}");
        }
    }

    #[test]
    fn angles_give_their_matrix_back() {
        let quarter = std::f32::consts::FRAC_PI_2;
        for a in [[0.0; 3], [0.3, -0.7, 2.5], [-2.9, 1.2, -0.4], [0.5, quarter, 0.2], [0.5, -quarter, 0.2]] {
            let (m, n) = (rotation_matrix(a), rotation_matrix(rotation_angles(rotation_matrix(a))));
            assert!(m.iter().zip(n).all(|(a, b)| (a - b).abs() < 1e-3), "{a:?}: {m:?} {n:?}");
        }
    }

    /// What is at a place relative to another is at that place again when put back on it.
    #[test]
    fn relative_places_put_back() {
        let (turn, at) = (rotation_matrix([0.4, -1.1, 2.0]), [100.0, -20.0, 3000.0]);
        let mut placed = [0.0; 12];
        for r in 0..3 {
            placed[r * 4..r * 4 + 3].copy_from_slice(&turn[r * 3..r * 3 + 3]);
            placed[r * 4 + 3] = at[r];
        }
        let t = Transform { position: [103.0, -18.0, 3001.5], rotation: [-0.3, 0.2, 1.0], scale: [1.0, 2.0, 1.0] };
        let local = t.relative_to(&placed).unwrap();
        let (m, l) = (rotation_matrix(t.rotation), rotation_matrix(local.rotation));
        for r in 0..3 {
            let row = &turn[r * 3..r * 3 + 3];
            let back = (0..3).map(|k| row[k] * local.position[k]).sum::<f32>() + at[r];
            assert!((back - t.position[r]).abs() < 1e-2, "{back} {}", t.position[r]);
            for c in 0..3 {
                let back = (0..3).map(|k| row[k] * l[k * 3 + c]).sum::<f32>();
                assert!((back - m[r * 3 + c]).abs() < 1e-3);
            }
        }
        assert_eq!(t.relative_to(&IDENTITY), Some(t));
        placed[0] *= 2.0;
        assert_eq!(t.relative_to(&placed), None);
    }

    #[test]
    fn a_place_in_a_file_is_in_the_world_again() {
        let turn = rotation_matrix([0.4, -1.1, 2.0]);
        let mut placed = [0.0; 12];
        for r in 0..3 {
            placed[r * 4..r * 4 + 3].copy_from_slice(&turn[r * 3..r * 3 + 3]);
            placed[r * 4 + 3] = [100.0, -20.0, 3000.0][r];
        }
        let t = Transform { position: [103.0, -18.0, 3001.5], rotation: [-0.3, 0.2, 1.0], scale: [1.0, 2.0, 1.0] };
        let back = t.relative_to(&placed).unwrap().in_world(&placed);
        assert!(back.position.iter().zip(t.position).all(|(a, b)| (a - b).abs() < 1e-2), "{back:?}");
        let (m, n) = (rotation_matrix(back.rotation), rotation_matrix(t.rotation));
        assert!(m.iter().zip(n).all(|(a, b)| (a - b).abs() < 1e-3));
    }
}
