// Sculpting and painting the terrain with brushes, as Blender's sculpt mode does: the panel and the mouse (sculpt_panel) give the brush, its
// settings and the ray under the cursor; on the game's thread, between frames, this finds the ground the ray meets, applies
// the brush to the loaded tiles' heights (height_edit) or materials (material_edit) along the stroke, and keeps what each stroke overwrote to undo it.
// What it is doing is shared with the panel in INPUT and OUTPUT; the edited tiles are saved into the mod with the rest.

use crate::profile::engines::modulesystem::terrain::ground_collision::GroundCollision;
use crate::profile::engines::modulesystem::terrain::height_edit::{HeightEdit, Heights, Under, Undo};
use crate::profile::engines::modulesystem::terrain::material_edit::{self, MaterialEdit, MaterialKind, MaterialUndo};
use crate::horizon::fs::mod_writer::{ModBuilder, Project};
use crate::profile::engines::modulesystem::terrain::tile_tree::TileTree;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// What the brush changes: the ground's shape, or its material.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Sculpt,
    Paint,
}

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
    pub mode: Mode,
    pub brush: Brush,
    /// The material painted.
    pub material: Option<u8>,
    /// Metres.
    pub radius: f32,
    /// 0 to 1: Blender's default is 0.5.
    pub strength: f32,
    pub falloff: Falloff,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { mode: Mode::Sculpt, brush: Brush::Raise, material: None, radius: 12.0, strength: 0.5, falloff: Falloff::Smooth }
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
    /// While painting: the ground's texel under the cursor, and the materials used in its tile.
    pub texel: Option<[u8; 4]>,
    pub nearby: Arc<Vec<u8>>,
    /// The tiles edited, and what went wrong.
    pub tiles: usize,
    pub status: String,
}

static INPUT: Mutex<Option<Input>> = Mutex::new(None);
static OUTPUT: Mutex<Option<Output>> = Mutex::new(None);
/// What is asked of the strokes, in order.
static ASKED: Mutex<Vec<Ask>> = Mutex::new(Vec::new());
/// Strokes made since `take_made`.
static MADE: AtomicUsize = AtomicUsize::new(0);
/// The strokes made, each with its number, and the last one made and not taken back (0: none): the ground as it is now.
static LAST: AtomicUsize = AtomicUsize::new(0);
static NOW: AtomicUsize = AtomicUsize::new(0);
/// The same of the ground staged, and of the ground the mod has.
static STAGED: AtomicUsize = AtomicUsize::new(0);
static SAVED: AtomicUsize = AtomicUsize::new(0);

pub fn set_input(input: Input) {
    *INPUT.lock().unwrap() = Some(input);
}

pub fn output() -> Output {
    OUTPUT.lock().unwrap().clone().unwrap_or_default()
}

pub enum Ask {
    /// The last stroke taken back.
    Undo,
    /// The last one taken back made again.
    Redo,
    /// Those taken back are not made again.
    ForgetUndone,
}

pub fn ask(what: Ask) {
    ASKED.lock().unwrap().push(what);
}

/// How many strokes were made since the last call.
pub fn take_made() -> usize {
    MADE.swap(0, Ordering::Relaxed)
}

/// Whether a change is not in the mod yet.
pub fn unsaved() -> bool {
    NOW.load(Ordering::Relaxed) != SAVED.load(Ordering::Relaxed)
}

/// The mod has what was staged.
pub fn mark_saved() {
    SAVED.store(STAGED.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// Adds the edited tiles to `staged`, where the save puts the other changes. On the game's thread.
pub fn stage(staged: &mut ModBuilder, project: &Project) -> Result<(), String> {
    let mut game = game();
    if game.edit.tiles().next().is_some() || game.paint.tiles().next().is_some() {
        let game = &mut *game;
        crate::profile::engines::modulesystem::terrain::height_save::stage(staged, project, &game.edit)?;
        crate::profile::engines::modulesystem::terrain::material_save::stage(staged, project, &game.paint)?;
        game.collision.stage(staged, project, &game.edit, &game.paint)?;
        game.edit.staged();
        game.paint.staged();
    }
    STAGED.store(NOW.load(Ordering::Relaxed), Ordering::Relaxed);
    Ok(())
}

/// What a stroke overwrote.
enum Overwritten {
    Heights(Undo),
    Ground(MaterialUndo),
}

impl Overwritten {
    fn is_empty(&self) -> bool {
        match self {
            Overwritten::Heights(u) => u.is_empty(),
            Overwritten::Ground(u) => u.is_empty(),
        }
    }
}

/// The stroke under way.
struct Stroke {
    undo: Overwritten,
    /// Where the last dab was.
    last: [f32; 3],
    /// The height Flatten brings the ground to.
    plane: f32,
    brush: Brush,
}

#[derive(Default)]
pub struct Game {
    pub edit: HeightEdit,
    pub paint: MaterialEdit,
    collision: GroundCollision,
    stroke: Option<Stroke>,
    /// What each stroke overwrote, and what taking each back did.
    done: Vec<(usize, Overwritten)>,
    undone: Vec<(usize, Overwritten)>,
    /// The tile `nearby` is of (its depth and cell), and the changes there were then.
    nearby_of: Option<((u32, u32), usize)>,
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
fn ground_under(heights: &Heights, high: f32, eye: [f32; 3], way: [f32; 3], far: f32) -> Option<[f32; 3]> {
    let at = |t: f32| [eye[0] + way[0] * t, eye[1] + way[1] * t, eye[2] + way[2] * t];
    let mut spacing = heights.at(eye[0], eye[2])?.1;
    let (mut t, mut above) = (0.0f32, None);
    while t <= far {
        let p = at(t);
        // Going up above every height there is.
        if p[1] > high && way[1] >= 0.0 {
            return None;
        }
        match heights.at(p[0], p[2]) {
            Some((h, s)) => {
                spacing = s;
                if p[1] <= h {
                    let mut lo = above?;
                    let mut hi = t;
                    for _ in 0..24 {
                        let mid = (lo + hi) * 0.5;
                        let m = at(mid);
                        match heights.at(m[0], m[2]) {
                            Some((h, _)) if m[1] <= h => hi = mid,
                            _ => lo = mid,
                        }
                    }
                    let p = at(hi);
                    return Some([p[0], heights.at(p[0], p[2])?.0, p[2]]);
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
fn ring(heights: &Heights, c: [f32; 3], radius: f32) -> Vec<[f32; 3]> {
    (0..=SIDES)
        .map(|i| {
            let a = i as f32 / SIDES as f32 * std::f32::consts::TAU;
            let (x, z) = (c[0] + radius * a.cos(), c[2] + radius * a.sin());
            [x, heights.at(x, z).map_or(c[1], |h| h.0), z]
        })
        .collect()
}

/// The height Flatten brings the ground to when the stroke starts at `c`: under the press, with Ctrl, else the average
/// over the brush's circle (Blender's area plane).
fn plane_at(heights: &Heights, c: [f32; 3], radius: f32, under_press: bool) -> f32 {
    if under_press {
        return c[1];
    }
    let step = heights.at(c[0], c[2]).map_or(radius, |h| h.1).max(radius / 16.0);
    let (mut sum, mut n) = (0.0, 0);
    let mut z = -radius;
    while z <= radius {
        let mut x = -radius;
        while x <= radius {
            if x * x + z * z <= radius * radius {
                if let Some((h, _)) = heights.at(c[0] + x, c[2] + z) {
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

/// The ground around a dab: for each point of a grid as fine as the texels, the mean height of the eight points next to it.
struct Around {
    /// The first point, their spacing, and how many there are to a side.
    origin: [f32; 2],
    spacing: f32,
    side: usize,
    mean: Vec<Option<f32>>,
}

impl Around {
    fn new(heights: &Heights, c: [f32; 3], radius: f32, spacing: f32) -> Self {
        // Two points past the brush: one to average, one for a point between the last two.
        let reach = (radius / spacing).ceil() as usize + 2;
        let side = 2 * reach + 1;
        // On the texels, whose places are whole multiples of the spacing.
        let origin = [c[0], c[2]].map(|v| ((v / spacing).round() - reach as f32) * spacing);
        let ground: Vec<Option<f32>> =
            (0..side * side).map(|i| heights.at(origin[0] + (i % side) as f32 * spacing, origin[1] + (i / side) as f32 * spacing).map(|h| h.0)).collect();
        let mean = (0..side * side)
            .map(|i| {
                let (col, row) = (i % side, i / side);
                let (mut sum, mut n) = (0.0, 0);
                for r in row.saturating_sub(1)..(row + 2).min(side) {
                    for k in col.saturating_sub(1)..(col + 2).min(side) {
                        if let Some(h) = ground[r * side + k].filter(|_| (k, r) != (col, row)) {
                            sum += h;
                            n += 1;
                        }
                    }
                }
                (n > 0).then(|| sum / n as f32)
            })
            .collect();
        Around { origin, spacing, side, mean }
    }

    /// The mean at (x, z), between the grid's points.
    fn at(&self, x: f32, z: f32) -> Option<f32> {
        let of = |v: f32, from: f32| ((v - from) / self.spacing).clamp(0.0, (self.side - 1) as f32);
        let (u, v) = (of(x, self.origin[0]), of(z, self.origin[1]));
        let (col, row) = ((u as usize).min(self.side - 2), (v as usize).min(self.side - 2));
        let (fu, fv) = (u - col as f32, v - row as f32);
        let point = |k: usize, r: usize| self.mean[r * self.side + k];
        let top = point(col, row)? * (1.0 - fu) + point(col + 1, row)? * fu;
        let bottom = point(col, row + 1)? * (1.0 - fu) + point(col + 1, row + 1)? * fu;
        Some(top * (1.0 - fv) + bottom * fv)
    }
}

/// The weight of a dab at `c` at the point (x, z); none outside the brush.
fn weight(s: &Settings, c: [f32; 3], x: f32, z: f32) -> Option<f32> {
    let d = ((x - c[0]).powi(2) + (z - c[2]).powi(2)).sqrt();
    (d < s.radius).then(|| falloff(s.falloff, 1.0 - d / s.radius) * s.strength)
}

/// One dab of the brush at `c`.
fn dab(g: &mut Game, tree: &TileTree, heights: &Heights, c: [f32; 3], s: &Settings, brush: Brush, plane: f32, undo: &mut Undo) -> Result<usize, String> {
    let (low, high) = tree.range().ok_or("the terrain's height range could not be read")?;
    let r = s.radius;
    let neighbour = heights.at(c[0], c[2]).map_or(1.0, |h| h.1);
    let around = (brush == Brush::Smooth).then(|| Around::new(heights, c, r, neighbour));
    let new = |x: f32, z: f32, now: f32| {
        let Some(w) = weight(s, c, x, z) else { return now };
        let h = match brush {
            // As Blender's draw brush: the offset scales with the radius, and a dab is a SPACING of it.
            Brush::Raise => now + w * r * SPACING,
            Brush::Lower => now - w * r * SPACING,
            Brush::Flatten => now + (plane - now) * w,
            Brush::Smooth => around.as_ref().and_then(|a| a.at(x, z)).map_or(now, |mean| now + (mean - now) * w),
        };
        h.clamp(low, high)
    };
    g.edit.set_region([c[0] - r, c[2] - r, c[0] + r, c[2] + r], new, undo)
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
    if let Overwritten::Heights(undo) = &stroke.undo {
        g.edit.refresh_tiles(undo)?;
    }
    let number = LAST.fetch_add(1, Ordering::Relaxed) + 1;
    g.done.push((number, stroke.undo));
    NOW.store(number, Ordering::Relaxed);
    g.undone.clear();
    MADE.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// Puts back what `was` overwrote. Returns what that overwrote.
fn put_back(g: &mut Game, was: &Overwritten) -> Result<Overwritten, String> {
    Ok(match was {
        Overwritten::Heights(was) => {
            let now = g.edit.restore(was)?;
            g.edit.refresh_tiles(was)?;
            Overwritten::Heights(now)
        }
        Overwritten::Ground(was) => Overwritten::Ground(g.paint.restore(was)?),
    })
}

/// What the sculpting does between two frames, on the game's main thread.
pub fn step() {
    let Some(input) = *INPUT.lock().unwrap() else { return };
    let mut g = game();
    let g = &mut *g;
    let mut out = output();
    out.status.clear();
    let mut run = || -> Result<(), String> {
        // Once no stroke is under way.
        for ask in if g.stroke.is_none() { std::mem::take(&mut *ASKED.lock().unwrap()) } else { Vec::new() } {
            match ask {
                Ask::Undo => {
                    let Some((number, was)) = g.done.pop() else { continue };
                    let now = put_back(g, &was)?;
                    g.undone.push((number, now));
                    NOW.store(g.done.last().map_or(0, |d| d.0), Ordering::Relaxed);
                }
                Ask::Redo => {
                    let Some((number, was)) = g.undone.pop() else { continue };
                    let now = put_back(g, &was)?;
                    g.done.push((number, now));
                    NOW.store(number, Ordering::Relaxed);
                }
                Ask::ForgetUndone => g.undone.clear(),
            }
        }
        let tree = TileTree::current();
        if let Some(tree) = &tree {
            g.edit.keep(tree)?;
            g.paint.keep(tree)?;
            // Once a stroke is done: its dabs come faster than the collision is made.
            if g.stroke.is_none() {
                g.collision.keep(&g.edit, &g.paint)?;
            }
        }
        if !input.on {
            if g.was_on {
                g.was_on = false;
                end_stroke(g)?;
                out = Output { tiles: out.tiles, ..Default::default() };
            }
            return Ok(());
        }
        g.was_on = true;
        let tree = tree.ok_or("No terrain is loaded.")?;
        let heights = Heights::new(&tree).ok_or("the terrain's height range could not be read")?;
        if let Some((eye, way)) = input.ray {
            let far = crate::profile::engines::modulesystem::engine::debug::debug_camera::CAMERA.get().and_then(|c| (c.depth_range)()).ok_or("The camera's depth range is not known.")?.1;
            out.ground = ground_under(&heights, tree.range().map_or(f32::MAX, |r| r.1), eye, way, far);
        }
        let s = input.settings;
        if let Some(c) = out.ground {
            out.outer = ring(&heights, c, s.radius);
            out.inner = ring(&heights, c, s.radius * s.strength);
        } else {
            out.outer.clear();
            out.inner.clear();
        }
        out.texel = None;
        if s.mode == Mode::Paint {
            crate::profile::engines::modulesystem::terrain::ground_palette::load(&crate::profile::engines::modulesystem::scene::static_compound_body_mgr::field().ok_or("the game's current field is not known")?)?;
            if let Some(under) = out.ground.and_then(|c| Under::find::<MaterialKind>(&tree, c[0], c[2])) {
                out.texel = Some(under.texel());
                let of = Some((under.at(), g.paint.edits()));
                if g.nearby_of != of {
                    g.nearby_of = of;
                    out.nearby = Arc::new(material_edit::used(&under.all()).into_iter().collect());
                }
            }
        }
        if !input.down || (s.mode == Mode::Paint && s.material.is_none()) {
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
                    let undo = match s.mode {
                        Mode::Sculpt => Overwritten::Heights(Undo::default()),
                        Mode::Paint => Overwritten::Ground(MaterialUndo::default()),
                    };
                    Stroke { undo, last: c, plane: plane_at(&heights, c, s.radius, input.ctrl), brush }
                });
                let written = match (&mut stroke.undo, s.material) {
                    (Overwritten::Heights(undo), _) => dab(g, &tree, &heights, c, &s, stroke.brush, stroke.plane, undo),
                    (Overwritten::Ground(undo), Some(id)) => {
                        let r = s.radius;
                        g.paint.paint([c[0] - r, c[2] - r, c[0] + r, c[2] + r], id, |x, z| weight(&s, c, x, z).unwrap_or(0.0), undo)
                    }
                    (Overwritten::Ground(_), None) => Ok(0),
                };
                stroke.last = c;
                g.stroke = Some(stroke);
                written?;
            }
        }
        Ok(())
    };
    let ran = run();
    out.status = ran.err().or_else(|| g.collision.problem().map(str::to_string)).unwrap_or_default();
    out.tiles = g.edit.tiles().map(|t| t.0).chain(g.paint.tiles().map(|t| t.0)).collect::<std::collections::BTreeSet<_>>().len();
    publish(out);
}
