// Rays, planes and turns, and points of the picture.

use super::*;

/// How far along `way` (through the object) the mouse's ray passes nearest; None seen end on.
pub(super) fn along(view: &View, size: V2, at: &Transform, way: V3, mouse: V2) -> Option<f32> {
    let (ray, between) = (view.ray(mouse, size), sub(at.position, view.eye));
    let (rr, rw) = (dot(ray, ray), dot(ray, way));
    let apart = rr - rw * rw;
    (apart >= ACROSS * ACROSS * rr * 0.1).then(|| (rw * dot(ray, between) - rr * dot(way, between)) / apart)
}

/// Where the mouse's ray meets the plane through the object across `n`; None seen edge on.
pub(super) fn in_plane(view: &View, size: V2, at: &Transform, n: V3, mouse: V2) -> Option<V3> {
    let (ray, between) = (view.ray(mouse, size), sub(at.position, view.eye));
    let (rr, rn) = (dot(ray, ray), dot(ray, n));
    (rn * rn >= ACROSS * ACROSS * rr * 0.1).then(|| add(view.eye, scale(ray, dot(between, n) / rn)))
}

/// The matrix (by rows) that turns by an angle about a unit axis.
pub(super) fn about(a: V3, by: f32) -> [f32; 9] {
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

pub(super) fn product(a: [f32; 9], b: [f32; 9]) -> [f32; 9] {
    std::array::from_fn(|i| (0..3).map(|k| a[i / 3 * 3 + k] * b[k * 3 + i % 3]).sum())
}

/// How far a point is from a line between two.
pub(super) fn off(p: V2, a: V2, b: V2) -> f32 {
    let (d, e) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let t = ((e[0] * d[0] + e[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-6)).clamp(0.0, 1.0);
    (e[0] - t * d[0]).hypot(e[1] - t * d[1])
}

/// Whether a point is inside a convex polygon (either winding).
pub(super) fn inside(p: V2, poly: &[V2]) -> bool {
    let side = |a: V2, b: V2| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let s: Vec<f32> = (0..poly.len()).map(|i| side(poly[i], poly[(i + 1) % poly.len()])).collect();
    s.iter().all(|&v| v >= 0.0) || s.iter().all(|&v| v <= 0.0)
}

pub(super) fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(super) fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(super) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn scale(a: V3, by: f32) -> V3 {
    a.map(|v| v * by)
}

pub(super) fn normal(a: V3) -> V3 {
    scale(a, 1.0 / dot(a, a).sqrt().max(1e-6))
}
