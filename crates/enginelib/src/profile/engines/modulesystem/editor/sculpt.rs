// Sculpting the terrain with brushes, as Blender's sculpt mode does: the panel and the mouse (sculpt_panel) give the brush, its
// settings and the ray under the cursor; on the game's thread, between frames, this finds the ground the ray meets, applies
// the brush to the loaded tiles' heights (height_edit) along the stroke, and keeps what each stroke overwrote to undo it.
// What it is doing is shared with the panel in INPUT and OUTPUT; the edited tiles are saved into the mod with the rest.

use super::height_edit::{height_at, HeightEdit, Undo};
use crate::horizon::fs::mod_writer::{ModBuilder, Project};
use crate::profile::engines::modulesystem::terrain::tile_tree::TileTree;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Brush {
    Raise,
    Lower,
    Smooth,
    Flatten,
}

/// The falloff curves of Blender's brushes (the third, Constant there, is Flat here).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Falloff {
    Smooth,
    Sphere,
    Flat,
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub brush: Brush,
    /// Metres.
    pub radius: f32,
    /// 0 to 1: Blender's default is 0.5.
    pub strength: f32,
    pub falloff: Falloff,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { brush: Brush::Raise, radius: 12.0, strength: 0.5, falloff: Falloff::Smooth }
    }
}

/// What the panel asks for, every frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    /// Sculpt mode is on.
    pub on: bool,
    /// The ray under the cursor (eye, unit direction); none while the radius or strength is being dragged.
    pub ray: Option<([f32; 3], [f32; 3])>,
    /// The left button is held in a stroke.
    pub down: bool,
    /// Shift (the opposite brush) and Ctrl (flatten to the height under the press).
    pub shift: bool,
    pub ctrl: bool,
    pub settings: Settings,
}

/// What the panel shows.
#[derive(Clone, Debug, Default)]
pub struct Output {
    /// The ground under the cursor, the brush's edge on the ground around it, and where its strength reaches (Blender's
    /// inner circle).
    pub ground: Option<[f32; 3]>,
    pub outer: Vec<[f32; 3]>,
    pub inner: Vec<[f32; 3]>,
    /// The tiles edited, the strokes that can be undone, and what went wrong.
    pub tiles: usize,
    pub strokes: usize,
    pub status: String,
}

static INPUT: Mutex<Option<Input>> = Mutex::new(None);
static OUTPUT: Mutex<Option<Output>> = Mutex::new(None);
/// Undo requests made, and answered.
static UNDOS: AtomicUsize = AtomicUsize::new(0);
/// Changes made (strokes and undos), the count when staged and when that was saved.
static CHANGES: AtomicUsize = AtomicUsize::new(0);
static STAGED: AtomicUsize = AtomicUsize::new(0);
static SAVED: AtomicUsize = AtomicUsize::new(0);

pub fn set_input(input: Input) {
    *INPUT.lock().unwrap() = Some(input);
}

pub fn output() -> Output {
    OUTPUT.lock().unwrap().clone().unwrap_or_default()
}

/// Asks for the last stroke to be undone.
pub fn undo() {
    UNDOS.fetch_add(1, Ordering::Relaxed);
}

/// Whether a change is not in the mod yet.
pub fn unsaved() -> bool {
    CHANGES.load(Ordering::Relaxed) != SAVED.load(Ordering::Relaxed)
}

/// The mod has what was staged.
pub fn mark_saved() {
    SAVED.store(STAGED.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// Adds the edited tiles to `staged`, where the save puts the other changes. On the game's thread.
pub fn stage(staged: &mut ModBuilder, project: &Project) -> Result<(), String> {
    let game = game();
    if game.edit.tiles().next().is_some() {
        super::height_save::stage(staged, project, &game.edit)?;
    }
    STAGED.store(CHANGES.load(Ordering::Relaxed), Ordering::Relaxed);
    Ok(())
}

/// The stroke under way.
struct Stroke {
    undo: Undo,
    /// Where the last dab was.
    last: [f32; 3],
    /// The height Flatten brings the ground to.
    plane: f32,
    brush: Brush,
}

#[derive(Default)]
pub struct Game {
    pub edit: HeightEdit,
    stroke: Option<Stroke>,
    done: Vec<Undo>,
    undos_answered: usize,
    was_on: bool,
}


fn game() -> std::sync::MutexGuard<'static, Game> {
    static G: std::sync::OnceLock<Mutex<Game>> = std::sync::OnceLock::new();
    G.get_or_init(Mutex::default).lock().unwrap()
}

/// Blender's falloff curves of t, 0 at the brush's edge to 1 at its centre.
fn falloff(curve: Falloff, t: f32) -> f32 {
    match curve {
        Falloff::Smooth => t * t * (3.0 - 2.0 * t),
        Falloff::Sphere => (2.0 * t - t * t).sqrt(),
        Falloff::Flat => 1.0,
    }
}

/// How far a dab is from the last, as a fraction of the brush's diameter: Blender's default spacing.
const SPACING: f32 = 0.1;
/// Points of the circles drawn.
const SIDES: usize = 64;

/// Where the ray meets the ground the tiles hold: marched in steps of the texel spacing, then narrowed down.
fn ground_under(tree: &TileTree, eye: [f32; 3], way: [f32; 3], far: f32) -> Option<[f32; 3]> {
    let at = |t: f32| [eye[0] + way[0] * t, eye[1] + way[1] * t, eye[2] + way[2] * t];
    let mut spacing = height_at(tree, eye[0], eye[2])?.1;
    let high = tree.range()?.1;
    let (mut t, mut above) = (0.0f32, None);
    while t <= far {
        let p = at(t);
        // Going up above every height there is.
        if p[1] > high && way[1] >= 0.0 {
            return None;
        }
        match height_at(tree, p[0], p[2]) {
            Some((h, s)) => {
                spacing = s;
                if p[1] <= h {
                    let mut lo = above?;
                    let mut hi = t;
                    for _ in 0..24 {
                        let mid = (lo + hi) * 0.5;
                        let m = at(mid);
                        match height_at(tree, m[0], m[2]) {
                            Some((h, _)) if m[1] <= h => hi = mid,
                            _ => lo = mid,
                        }
                    }
                    let p = at(hi);
                    return Some([p[0], height_at(tree, p[0], p[2])?.0, p[2]]);
                }
                above = Some(t);
            }
            None => above = None,
        }
        t += spacing;
    }
    None
}

/// The circle of `radius` metres around `c` on the ground.
fn ring(tree: &TileTree, c: [f32; 3], radius: f32) -> Vec<[f32; 3]> {
    (0..=SIDES)
        .map(|i| {
            let a = i as f32 / SIDES as f32 * std::f32::consts::TAU;
            let (x, z) = (c[0] + radius * a.cos(), c[2] + radius * a.sin());
            [x, height_at(tree, x, z).map_or(c[1], |h| h.0), z]
        })
        .collect()
}

/// The height Flatten brings the ground to when the stroke starts at `c`: under the press, with Ctrl, else the average
/// over the brush's circle (Blender's area plane).
fn plane_at(tree: &TileTree, c: [f32; 3], radius: f32, under_press: bool) -> f32 {
    if under_press {
        return c[1];
    }
    let step = height_at(tree, c[0], c[2]).map_or(radius, |h| h.1).max(radius / 16.0);
    let (mut sum, mut n) = (0.0, 0);
    let mut z = -radius;
    while z <= radius {
        let mut x = -radius;
        while x <= radius {
            if x * x + z * z <= radius * radius {
                if let Some((h, _)) = height_at(tree, c[0] + x, c[2] + z) {
                    sum += h;
                    n += 1;
                }
            }
            x += step;
        }
        z += step;
    }
    if n == 0 { c[1] } else { sum / n as f32 }
}

/// One dab of the brush at `c`.
fn dab(g: &mut Game, tree: &TileTree, c: [f32; 3], s: &Settings, brush: Brush, plane: f32, undo: &mut Undo) -> Result<usize, String> {
    let (low, high) = tree.range().ok_or("the terrain's height range could not be read")?;
    let r = s.radius;
    let neighbour = height_at(tree, c[0], c[2]).map_or(1.0, |h| h.1);
    let shape = |x: f32, z: f32| {
        let d = ((x - c[0]).powi(2) + (z - c[2]).powi(2)).sqrt();
        (d < r).then(|| falloff(s.falloff, 1.0 - d / r) * s.strength)
    };
    let new = |x: f32, z: f32, now: f32| {
        let Some(w) = shape(x, z) else { return now };
        let h = match brush {
            // As Blender's draw brush: the offset scales with the radius, and a dab is a SPACING of it.
            Brush::Raise => now + w * r * SPACING,
            Brush::Lower => now - w * r * SPACING,
            Brush::Flatten => now + (plane - now) * w,
            Brush::Smooth => {
                let around: Vec<f32> = [(-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (0.0, 1.0), (1.0, 1.0)]
                    .iter()
                    .filter_map(|(dx, dz)| height_at(tree, x + dx * neighbour, z + dz * neighbour).map(|h| h.0))
                    .collect();
                if around.is_empty() { now } else { now + (around.iter().sum::<f32>() / around.len() as f32 - now) * w }
            }
        };
        h.clamp(low, high)
    };
    g.edit.set_region_undoable([c[0] - r, c[2] - r, c[0] + r, c[2] + r], new, Some(undo))
}

fn publish(out: Output) {
    *OUTPUT.lock().unwrap() = Some(out);
}

/// Ends the stroke: the game makes what it derives from the heights again, and the stroke can be undone.
fn end_stroke(g: &mut Game) -> Result<(), String> {
    let Some(stroke) = g.stroke.take() else { return Ok(()) };
    if stroke.undo.is_empty() {
        return Ok(());
    }
    g.edit.refresh_tiles(&HeightEdit::tiles_of(&stroke.undo))?;
    g.done.push(stroke.undo);
    CHANGES.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// What the sculpting does between two frames, on the game's main thread.
pub fn step() {
    let Some(input) = *INPUT.lock().unwrap() else { return };
    let mut g = game();
    let g = &mut *g;
    let mut out = output();
    out.status.clear();
    let mut run = || -> Result<(), String> {
        if !input.on {
            if g.was_on {
                g.was_on = false;
                end_stroke(g)?;
                out = Output { tiles: out.tiles, strokes: g.done.len(), ..Default::default() };
            }
            return Ok(());
        }
        g.was_on = true;
        let tree = TileTree::current().ok_or("No terrain is loaded.")?;
        // An undo asked for while no stroke is under way.
        let asked = UNDOS.load(Ordering::Relaxed);
        if asked != g.undos_answered {
            g.undos_answered = asked;
            if g.stroke.is_none() {
                if let Some(undo) = g.done.pop() {
                    g.edit.restore(&undo)?;
                    g.edit.refresh_tiles(&HeightEdit::tiles_of(&undo))?;
                    CHANGES.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        if let Some((eye, way)) = input.ray {
            let far = super::camera::CAMERA.get().and_then(|c| (c.depth_range)()).ok_or("The camera's depth range is not known.")?.1;
            out.ground = ground_under(&tree, eye, way, far);
        }
        let s = input.settings;
        if let Some(c) = out.ground {
            out.outer = ring(&tree, c, s.radius);
            out.inner = ring(&tree, c, s.radius * s.strength);
        } else {
            out.outer.clear();
            out.inner.clear();
        }
        if !input.down {
            end_stroke(g)?;
        } else if let Some(c) = out.ground {
            let moved = g.stroke.as_ref().is_none_or(|k| ((c[0] - k.last[0]).powi(2) + (c[2] - k.last[2]).powi(2)).sqrt() >= s.radius * 2.0 * SPACING);
            if moved {
                let mut stroke = g.stroke.take().unwrap_or_else(|| {
                    // Ctrl flattens to the height under the press; Shift is the opposite brush.
                    let brush = match (input.ctrl, s.brush, input.shift) {
                        (true, _, _) => Brush::Flatten,
                        (_, Brush::Raise, true) => Brush::Lower,
                        (_, Brush::Lower, true) => Brush::Raise,
                        (_, b, _) => b,
                    };
                    Stroke { undo: Undo::default(), last: c, plane: plane_at(&tree, c, s.radius, input.ctrl), brush }
                });
                let written = dab(g, &tree, c, &s, stroke.brush, stroke.plane, &mut stroke.undo);
                stroke.last = c;
                g.stroke = Some(stroke);
                written?;
            }
        }
        Ok(())
    };
    if let Err(e) = run() {
        out.status = e;
    }
    out.tiles = g.edit.tiles().count();
    out.strokes = g.done.len();
    publish(out);
}
