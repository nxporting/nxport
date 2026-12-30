// The rails of the map files the editor shows: their curves dashed, their points as squares facing the view, and the one
// selected, with its point's handle, over everything.

use super::*;

/// A rail point's handle, and the size of the mark at its outgoing end.
const HANDLE_COLOR: dev::Color = [0.3, 0.8, 1.0, 1.0];
const HANDLE_TIP: f32 = 0.5;


/// Pieces a bent part of a rail is drawn in.
const PIECES: usize = 24;

/// A rail the editor shows: its curve's pieces in the world (point, handle, handle, point), and whether it is selected.
pub struct DrawnRail {
    pub pieces: Vec<[Vec3; 4]>,
    pub selected: bool,
    /// Its points, where the scene may hide them (the selected rail's are drawn over everything, by the editor's UI).
    pub points: Vec<Vec3>,
    /// The selected point's handle: the point and the handle's two ends.
    pub handle: Option<[Vec3; 3]>,
}

static RAILS: Mutex<Vec<DrawnRail>> = Mutex::new(Vec::new());

/// The rails drawn while the editor has focus. Each rail's dashes are found when it first shows or
/// changes, not every frame.
pub fn show(rails: Vec<DrawnRail>) {
    use std::hash::{Hash, Hasher};
    let hashes: Vec<u64> = rails
        .iter()
        .map(|r| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            r.selected.hash(&mut h);
            for p in &r.pieces {
                p.iter().flatten().map(|v| v.to_bits()).for_each(|b| b.hash(&mut h));
            }
            h.finish()
        })
        .collect();
    let mut made = RAIL_HASHES.lock().unwrap();
    let mut sets: Vec<(usize, Vec<(Vec3, Vec3)>, bool)> = Vec::new();
    for (i, (r, h)) in rails.iter().zip(&hashes).enumerate() {
        if made.get(i) == Some(h) {
            continue;
        }
        let mut points: Vec<Vec3> = Vec::new();
        for &[a, b, c, e] in &r.pieces {
            // Straight where it has no handles.
            let steps = if b == a && c == e { 1 } else { PIECES };
            let at = |t: f32| -> Vec3 {
                let u = 1.0 - t;
                std::array::from_fn(|k| u * u * u * a[k] + 3.0 * u * u * t * b[k] + 3.0 * u * t * t * c[k] + t * t * t * e[k])
            };
            points.push(a);
            points.extend((1..=steps).map(|i| at(i as f32 / steps as f32)));
        }
        sets.push((i, dashes(&points), r.selected));
    }
    *made = hashes;
    drop(made);
    let selected: BTreeSet<u64> = rails.iter().enumerate().filter(|(_, r)| r.selected).map(|(i, _)| i as u64).collect();
    // In draw_rails' order (RAILS, SELECTED_RAILS, DASHED): the game's thread draws them while the UI's sets them.
    let mut shown = RAILS.lock().unwrap();
    *SELECTED_RAILS.lock().unwrap() = selected;
    let mut dashed = DASHED.lock().unwrap();
    dashed.truncate(rails.len());
    dashed.resize_with(rails.len(), Vec::new);
    for (i, d, _) in sets {
        dashed[i] = d;
    }
    let _old = std::mem::replace(&mut *shown, rails);
}

/// How big a rail's point is drawn, in pixels of the window, and its dark edge.
pub const POINT_SIZE: f32 = 6.0;
const POINT_EDGE: f32 = 1.0;
const POINT_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 0.9];
const POINT_EDGE_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.9];

/// Dash and gap lengths along a rail, in metres.
const DASH: f32 = 1.2;
const GAP: f32 = 0.8;

/// The dashes along a polyline: pieces of it DASH long, GAP apart.
fn dashes(points: &[Vec3]) -> Vec<(Vec3, Vec3)> {
    let mut out = Vec::new();
    let (mut on, mut left) = (true, DASH);
    let mut start = points.first().copied().unwrap_or([0.0; 3]);
    for w in points.windows(2) {
        let (mut from, to) = (w[0], w[1]);
        let mut length = dist2(from, to).sqrt();
        while length > 0.0 {
            let take = left.min(length);
            let t = take / length;
            let at: Vec3 = std::array::from_fn(|k| from[k] + (to[k] - from[k]) * t);
            if on {
                out.push((start, at));
            }
            start = at;
            from = at;
            length -= take;
            left -= take;
            if left <= 1e-4 {
                on = !on;
                left = if on { DASH } else { GAP };
            }
        }
    }
    out
}

fn dist2(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

/// Each rail's dashes (indexed as RAILS).
static DASHED: Mutex<Vec<Vec<(Vec3, Vec3)>>> = Mutex::new(Vec::new());

static RAIL_HASHES: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static SELECTED_RAILS: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

/// Whether there are rails to draw.
pub(super) fn any() -> bool {
    !RAILS.lock().unwrap().is_empty()
}

/// The rails shown: hidden by the scene, or (`on_top`) the one selected, over everything.
pub(super) unsafe fn draw(d: &DebugDraw, on_top: bool) {
    let rails = RAILS.lock().unwrap();
    if rails.is_empty() {
        return;
    }
    let Some((view, proj, _)) = d.view() else { return };
    let ctx = d.ctx;
    let selected = SELECTED_RAILS.lock().unwrap().clone();
    let dashed = DASHED.lock().unwrap();
    let planes = crate::profile::libs::sead::transform::frustum(&*view, &*proj);
    if !DevTools::apply_line_state(ctx, on_top) || !DevTools::begin_draw_imm(ctx, view, proj) {
        return;
    }
    let width = width();
    for (i, d) in dashed.iter().enumerate().filter(|(i, _)| selected.contains(&(*i as u64)) == on_top) {
        let color = if rails.get(i).is_some_and(|r| r.selected) { SELECTED_COLOR } else { COLOR };
        for (a, b) in d {
            let mid = std::array::from_fn(|k| (a[k] + b[k]) * 0.5);
            if crate::profile::libs::sead::transform::in_view(&planes, mid, DASH) {
                DevTools::draw_line_imm(ctx, a, b, &color, width);
            }
        }
    }
    // The points: squares facing the view, each a line as long as it is wide.
    if !on_top {
        let (m, p) = (&*view, &*proj);
        let Some((_, _, _, height)) = super::super::main_view::viewport() else { return };
        let pixel = width / crate::gpu::outline_width();
        for at in rails.iter().flat_map(|r| &r.points) {
            let ahead = -(m[8] * at[0] + m[9] * at[1] + m[10] * at[2] + m[11]);
            if ahead <= 0.0 || !crate::profile::libs::sead::transform::in_view(&planes, *at, 0.0) {
                continue;
            }
            for (size, color) in [(POINT_SIZE + 2.0 * POINT_EDGE, &POINT_EDGE_COLOR), (POINT_SIZE, &POINT_COLOR)] {
                let size = size * pixel;
                // Half of it in the world: the picture is 2 / proj[1][1] high a metre ahead.
                let half = size * ahead / (p[5].abs() * height as f32);
                let end = |s: f32| -> Vec3 { std::array::from_fn(|k| at[k] + s * half * m[k]) };
                DevTools::draw_line_imm(ctx, &end(-1.0), &end(1.0), color, size);
            }
        }
    }
    // The selected point's handle, through the point, over everything.
    if on_top {
        for [_, back, out] in rails.iter().filter_map(|r| r.handle) {
            DevTools::draw_line_imm(ctx, &back, &out, &HANDLE_COLOR, width);
            DevTools::draw_axis_imm(ctx, &[1.0, 0.0, 0.0, out[0], 0.0, 1.0, 0.0, out[1], 0.0, 0.0, 1.0, out[2]], HANDLE_TIP, width, 1.0);
        }
    }
}
