// Editing the terrain's tiles live: the tiles of the loaded area keep their texels in memory, which the game reads and the
// terrain is drawn from, so a change written there shows at once. A tile's texels include a border it shares with its
// neighbours, so a change is written to every tile that has the sample. What the game derives from the texels is made again by
// the game's own code. The edit is the same for each kind of tile (`Kind`): heights are 16-bit texels, with a pyramid of
// highest and lowest heights, the tile's range and the normal maps derived from them (the game's tool encodes the tile and the
// game decodes that; the normal maps it renders again); material maps (material_edit) are four bytes. On the game's main
// thread, between frames.

use crate::guest::memory::{as_the_game, readable_by_the_game};
use std::marker::PhantomData;
use crate::profile::engines::modulesystem::terrain::height_map_resource::HeightMapResource;
use crate::profile::engines::modulesystem::terrain::image_resource::View;
use crate::profile::engines::modulesystem::terrain::normal_map::{self, Queued};
use crate::profile::engines::modulesystem::terrain::tile_tree::{Tile, TileTree};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// A tile's place: the field, the depth, and the cell of that depth. The game loads a tile's resource and lets it go as the
/// camera moves; the place stays.
pub type Place = (String, u32, u32);

/// What a change overwrote: for each tile it wrote, its texels as they were (by their place in the tile), to put back.
pub struct TileUndo<T> {
    tiles: BTreeMap<Place, HashMap<usize, T>>,
}

impl<T> Default for TileUndo<T> {
    fn default() -> Self {
        TileUndo { tiles: BTreeMap::new() }
    }
}

impl<T> TileUndo<T> {
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }
}

pub type Undo = TileUndo<u16>;

/// A texel of a tile's memory.
pub trait Texel: Copy + PartialEq {
    /// The bytes it takes.
    const SIZE: u64;
    /// # Safety
    /// `at` is readable memory of the size.
    unsafe fn read(at: u64) -> Self;
    /// # Safety
    /// `at` is writable memory of the size.
    unsafe fn write(self, at: u64);
}

impl Texel for u16 {
    const SIZE: u64 = 2;
    unsafe fn read(at: u64) -> Self {
        (at as *const u16).read_unaligned()
    }
    unsafe fn write(self, at: u64) {
        (at as *mut u16).write_unaligned(self)
    }
}

impl Texel for [u8; 4] {
    const SIZE: u64 = 4;
    unsafe fn read(at: u64) -> Self {
        (at as *const [u8; 4]).read_unaligned()
    }
    unsafe fn write(self, at: u64) {
        (at as *mut [u8; 4]).write_unaligned(self)
    }
}

/// A kind of terrain tile: what its texels are, where the game keeps them, how a file becomes them, and what the game derives
/// from them.
pub trait Kind {
    type Texel: Texel;

    /// The tile of this kind in the cell of `height`, a loaded height tile: none where it is not loaded.
    fn of(tree: &TileTree, height: &Tile) -> Option<Tile>;

    /// The texels of the kind's file for a tile of `grid`'s size.
    fn decode(tree: &TileTree, file: &[u8], grid: &Grid) -> Result<Vec<Self::Texel>, String>;

    /// The file the running game loads the tile of `place` from.
    fn file_of(place: &Place) -> Option<Vec<u8>>;

    /// Makes what the game derives from the texels of `tiles` again. Returns the tiles that need `retry` later.
    fn refresh(tree: &TileTree, tiles: &[Tile]) -> Result<Vec<Tile>, String>;

    /// Tries again for a tile `refresh` returned; true if it still has to wait.
    fn retry(tree: &TileTree, tile: &Tile) -> Result<bool, String>;
}

/// The heights.
pub struct HeightKind;

impl Kind for HeightKind {
    type Texel = u16;

    fn of(_: &TileTree, height: &Tile) -> Option<Tile> {
        Some(*height)
    }

    fn decode(tree: &TileTree, file: &[u8], grid: &Grid) -> Result<Vec<u16>, String> {
        let codec = tree.height_map_resource().ok_or("the height map resource type was not found")?;
        Ok(codec.decode(file, grid.inner, grid.border)?.heights)
    }

    fn file_of(place: &Place) -> Option<Vec<u8>> {
        crate::profile::engines::modulesystem::terrain::height_save::loaded_file("hght", place)
    }

    fn refresh(tree: &TileTree, tiles: &[Tile]) -> Result<Vec<Tile>, String> {
        refresh(tree, tiles)
    }

    fn retry(tree: &TileTree, tile: &Tile) -> Result<bool, String> {
        Ok(normal_map::render_again(tree, tile)? == Queued::NoRecord)
    }
}

/// The ground heights the loaded tiles hold. Points near each other are in one tile: the last one is kept, so the tree is
/// walked only when a point leaves it. For use within one step between frames, in which the tiles stay.
pub struct Heights<'a> {
    tree: &'a TileTree,
    range: (f32, f32),
    last: RefCell<Option<Held>>,
}

/// A tile, its texels, and the square it answers for.
struct Held {
    tile: Tile,
    texels: Texels<u16>,
    cell: [f32; 4],
}

impl<'a> Heights<'a> {
    pub fn new(tree: &'a TileTree) -> Option<Self> {
        Some(Heights { tree, range: tree.range()?, last: RefCell::new(None) })
    }

    /// The ground height at the world point (x, z) (bilinear between texels), and the spacing of the texels there. None where
    /// no tile is loaded.
    pub fn at(&self, x: f32, z: f32) -> Option<(f32, f32)> {
        let mut last = self.last.borrow_mut();
        if !last.as_ref().is_some_and(|h| h.cell[0] <= x && x < h.cell[2] && h.cell[1] <= z && z < h.cell[3]) {
            let (tile, cell) = self.tree.tile_and_cell_at(x, z)?;
            let texels = Texels::of(&tile).ok()?;
            *last = Some(Held { tile, texels, cell });
        }
        let Held { tile, texels, .. } = last.as_ref()?;
        let view = &texels.view;
        let (low, high) = self.range;
        let spacing = tile.size / view.inner_width as f32;
        let border = view.border[0] * view.inner_width as f32;
        let u = ((x - (tile.center[0] - tile.size * 0.5)) / spacing + border).clamp(0.0, (view.width - 1) as f32);
        let v = ((z - (tile.center[1] - tile.size * 0.5)) / spacing + border).clamp(0.0, (view.height - 1) as f32);
        let (c0, r0) = (u.floor() as u32, v.floor() as u32);
        let (c1, r1) = ((c0 + 1).min(view.width - 1), (r0 + 1).min(view.height - 1));
        let (fu, fv) = (u - c0 as f32, v - r0 as f32);
        let texel = |c, r| f32::from(texels.get(c, r));
        let top = texel(c0, r0) * (1.0 - fu) + texel(c1, r0) * fu;
        let bottom = texel(c0, r1) * (1.0 - fu) + texel(c1, r1) * fu;
        Some((low + (high - low) * (top * (1.0 - fv) + bottom * fv) / 65535.0, spacing))
    }
}

/// An edited tile: its texels as they should be, whatever the game has loaded.
pub struct Edited<T> {
    pub(crate) grid: Grid,
    pub(crate) texels: Vec<T>,
    /// What the game's file of the tile holds, and what the mod's do: what the tile has when the game loads it again. With
    /// each, a texel that tells it from `texels` (none where they are the same).
    files: Vec<(Vec<T>, Option<usize>)>,
}

impl<T: Texel> Edited<T> {
    fn new(tile: &Tile, texels: &Texels<T>) -> Self {
        Self::with(Grid::of(tile, &texels.view), texels.all())
    }

    fn with(grid: Grid, texels: Vec<T>) -> Self {
        let files = vec![(texels.clone(), None)];
        Edited { grid, texels, files }
    }

    /// The tile where it is loaded: the one at its centre or one of those above it.
    fn loaded<K: Kind<Texel = T>>(&self, tree: &TileTree, place: &Place) -> Option<Tile> {
        loaded_at::<K>(tree, self.grid.center, (place.1, place.2))
    }

    /// Finds again what tells the files from the texels, where the texels changed.
    fn tell_apart(&mut self) {
        for (file, at) in &mut self.files {
            if at.is_none_or(|i| file[i] == self.texels[i]) {
                *at = file.iter().zip(&self.texels).position(|(a, b)| a != b);
            }
        }
    }

    /// Whether the loaded tile is as one of its files has it, not as edited: the game has loaded it again.
    fn loaded_again(&self, texels: &Texels<T>) -> bool {
        let cols = texels.view.width as usize;
        self.files.iter().any(|(file, at)| {
            at.is_some_and(|i| texels.get((i % cols) as u32, (i / cols) as u32) == file[i]) && texels.all() == *file
        })
    }
}

impl Edited<u16> {
    /// The file the game's tool would write for the tile.
    pub fn file(&self) -> Result<Vec<u8>, String> {
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
        let codec = tree.height_map_resource().ok_or("the height map resource type was not found")?;
        codec.encode(&self.texels, self.grid.inner, self.grid.border)
    }
}

/// The tiles edited since this was made.
pub struct TileEdit<K: Kind> {
    tiles: BTreeMap<Place, Edited<K::Texel>>,
    /// Tiles read from their files because a change came near them while they were not loaded, but not changed yet; none for
    /// a place the terrain has no tile at.
    read: HashMap<Place, Option<Edited<K::Texel>>>,
    /// Changes made, undoing one too.
    edits: usize,
    /// Tiles whose derived data is to be made again once the game has a record of it: it makes some a while after the tile.
    waiting: BTreeSet<Place>,
    kind: PhantomData<K>,
}

impl<K: Kind> Default for TileEdit<K> {
    fn default() -> Self {
        TileEdit { tiles: BTreeMap::new(), read: HashMap::new(), edits: 0, waiting: BTreeSet::new(), kind: PhantomData }
    }
}

pub type HeightEdit = TileEdit<HeightKind>;

/// How the ground differs from the game's in a rectangle.
pub struct Changed<'a> {
    /// The edited tiles there, the finest first.
    tiles: Vec<&'a Edited<u16>>,
    /// Metres for a step of a texel.
    step: f32,
}

impl Changed<'_> {
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// How much higher the ground is at the world point (x, z), in metres, between the texels of the finest tile.
    pub fn at(&self, x: f32, z: f32) -> f32 {
        let holds = |g: &Grid| (x - g.center[0]).abs() <= g.size * 0.5 && (z - g.center[1]).abs() <= g.size * 0.5;
        let Some(tile) = self.tiles.iter().find(|t| holds(&t.grid)) else { return 0.0 };
        let (g, (was, _)) = (&tile.grid, &tile.files[0]);
        let [x0, z0] = g.position(0, 0);
        let last = (g.side() - 1) as f32;
        let (u, v) = (((x - x0) / g.spacing()).clamp(0.0, last), ((z - z0) / g.spacing()).clamp(0.0, last));
        let (col, row) = ((u as u32).min(g.side() - 2), (v as u32).min(g.side() - 2));
        let (fu, fv) = (u - col as f32, v - row as f32);
        let change = |c: u32, r: u32| {
            let i = (r * g.side() + c) as usize;
            f32::from(tile.texels[i]) - f32::from(was[i])
        };
        let top = change(col, row) * (1.0 - fu) + change(col + 1, row) * fu;
        let bottom = change(col, row + 1) * (1.0 - fu) + change(col + 1, row + 1) * fu;
        (top * (1.0 - fv) + bottom * fv) * self.step
    }

    /// Whether the change somewhere inside a triangle (x, z of its corners) is more than `by` metres from the plane through the
    /// changes at its corners: what moving its corners alone leaves out.
    pub fn bends_in(&self, corners: [[f32; 2]; 3], by: f32) -> bool {
        let [a, b, c] = corners;
        let twice = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if twice == 0.0 {
            return false;
        }
        let low: [f32; 2] = std::array::from_fn(|k| a[k].min(b[k]).min(c[k]));
        let high: [f32; 2] = std::array::from_fn(|k| a[k].max(b[k]).max(c[k]));
        let area = [low[0], low[1], high[0], high[1]];
        let mut at_corners = None;
        self.tiles.iter().filter(|t| t.grid.meets(area)).any(|t| {
            let (g, was) = (&t.grid, &t.files[0].0);
            let [first, end] = g.texels_in(area);
            let row_changed = |row: u32| {
                let of = |col: u32| (row * g.side() + col) as usize;
                t.texels[of(first[0])..of(end[0])] != was[of(first[0])..of(end[0])]
            };
            if first[0] >= end[0] || !(first[1]..end[1]).any(row_changed) {
                return false;
            }
            let [ha, hb, hc] = *at_corners.get_or_insert_with(|| corners.map(|p| self.at(p[0], p[1])));
            (first[1]..end[1]).any(|row| {
                (first[0]..end[0]).any(|col| {
                    let p = g.position(col, row);
                    let v = ((p[0] - a[0]) * (c[1] - a[1]) - (p[1] - a[1]) * (c[0] - a[0])) / twice;
                    let w = ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) / twice;
                    let inside = v >= 0.0 && w >= 0.0 && v + w <= 1.0;
                    inside && (self.at(p[0], p[1]) - (ha + v * (hb - ha) + w * (hc - ha))).abs() > by
                })
            })
        })
    }
}

/// The loaded tile of the kind at `at` (depth and cell), whose centre is `center`: the finest there or one of those above it.
fn loaded_at<K: Kind>(tree: &TileTree, center: [f32; 2], at: (u32, u32)) -> Option<Tile> {
    let found = tree.tile_at(center[0], center[1])?;
    std::iter::once(found).chain(tree.tiles_above(&found)).find(|t| (t.level, t.index) == at).and_then(|t| K::of(tree, &t))
}

/// The finest loaded tile of the kind that holds the world point (x, z), and its texels.
pub struct Under<T> {
    tile: Tile,
    texels: Texels<T>,
    nearest: (u32, u32),
}

impl<T: Texel> Under<T> {
    pub fn find<K: Kind<Texel = T>>(tree: &TileTree, x: f32, z: f32) -> Option<Self> {
        let found = tree.tile_at(x, z)?;
        let tile = std::iter::once(found).chain(tree.tiles_above(&found)).filter_map(|t| K::of(tree, &t)).max_by_key(|t| t.level)?;
        let texels = Texels::of(&tile).ok()?;
        let nearest = Grid::of(&tile, &texels.view).nearest(x, z);
        Some(Under { tile, texels, nearest })
    }

    /// The texel nearest to the point.
    pub fn texel(&self) -> T {
        self.texels.get(self.nearest.0, self.nearest.1)
    }

    pub fn all(&self) -> Vec<T> {
        self.texels.all()
    }

    /// The tile's depth and cell.
    pub fn at(&self) -> (u32, u32) {
        (self.tile.level, self.tile.index)
    }
}

/// The place of a loaded tile.
fn place_of(tile: &Tile) -> Result<Place, String> {
    let field = crate::profile::libs::phive::static_compound::field().ok_or("the game's current field is not known")?;
    Ok((field, tile.level, tile.index))
}

/// Writes the texels `at` of a loaded tile.
fn write_texels<T: Texel>(tree: &TileTree, tile: &Tile, view: &View, at: impl Iterator<Item = (usize, T)>) {
    let cols = view.width as usize;
    let game = as_the_game();
    for (i, texel) in at {
        // SAFETY: a texel of a loaded tile, in the game's texture memory; the game reads it as plain memory.
        unsafe { texel.write(texel_at(view, (i % cols) as u32, (i / cols) as u32)) };
    }
    drop(game);
    tree.mark_changed(tile);
}

/// Where a tile's texels are in the world: its centre and side, and the texels it covers, with the border on each side.
#[derive(Clone, Copy)]
pub struct Grid {
    pub(crate) center: [f32; 2],
    pub(crate) size: f32,
    pub(crate) inner: u32,
    pub(crate) border: u32,
}

impl Grid {
    fn of(tile: &Tile, view: &View) -> Self {
        Grid { center: tile.center, size: tile.size, inner: view.inner_width, border: (view.width - view.inner_width) / 2 }
    }

    /// The texels to a side.
    pub(crate) fn side(&self) -> u32 {
        self.inner + 2 * self.border
    }

    pub(crate) fn spacing(&self) -> f32 {
        self.size / self.inner as f32
    }

    /// x and z of the point the texel at (column, row) holds.
    pub(crate) fn position(&self, col: u32, row: u32) -> [f32; 2] {
        let from = |center: f32, i: u32| center - self.size * 0.5 + (i as f32 - self.border as f32) * self.spacing();
        [from(self.center[0], col), from(self.center[1], row)]
    }

    /// The column and row of the texel nearest to the point.
    pub(crate) fn nearest(&self, x: f32, z: f32) -> (u32, u32) {
        let [x0, z0] = self.position(0, 0);
        let of = |at: f32, from: f32| ((at - from) / self.spacing()).round().clamp(0.0, (self.side() - 1) as f32) as u32;
        (of(x, x0), of(z, z0))
    }

    /// The texels that can be in the rectangle: the first column and row, and those after the last.
    pub(crate) fn texels_in(&self, area: [f32; 4]) -> [[u32; 2]; 2] {
        let origin = self.position(0, 0);
        let of = |at: f32, from: f32| (at - from) / self.spacing();
        let end = |at: f32, from: f32| ((of(at, from).ceil() + 1.0).max(0.0) as u32).min(self.side());
        [
            [of(area[0], origin[0]).floor().max(0.0) as u32, of(area[1], origin[1]).floor().max(0.0) as u32],
            [end(area[2], origin[0]), end(area[3], origin[1])],
        ]
    }

    /// Whether some texel, the border's too, is in the rectangle.
    pub(crate) fn meets(&self, area: [f32; 4]) -> bool {
        let reach = self.size * 0.5 + self.border as f32 * self.spacing();
        (0..2).all(|k| self.center[k] - reach <= area[k + 2] && area[k] <= self.center[k] + reach)
    }

    /// The cell of quarter `q` (bit 0 the side of larger x, bit 1 of larger z), whose tile has as many texels.
    fn quarter(&self, q: u32) -> Grid {
        let to = |bit: u32| if q >> bit & 1 != 0 { self.size * 0.25 } else { -self.size * 0.25 };
        Grid { center: [self.center[0] + to(0), self.center[1] + to(1)], size: self.size * 0.5, ..*self }
    }

    /// The texels in the rectangle that `new(x, z, now)` changes (which one, what it was, what it becomes), of a tile whose
    /// texels `texel` gives. An error `new` gives stops it.
    pub(crate) fn changes_with<T: Texel>(
        &self,
        area: [f32; 4],
        texel: impl Fn(u32, u32) -> T,
        new: impl Fn(f32, f32, T) -> Result<T, String>,
    ) -> Result<Vec<(usize, T, T)>, String> {
        let mut out = Vec::new();
        let [first, end] = self.texels_in(area);
        for row in first[1]..end[1] {
            for col in first[0]..end[0] {
                let [x, z] = self.position(col, row);
                if x < area[0] || x > area[2] || z < area[1] || z > area[3] {
                    continue;
                }
                let was = texel(col, row);
                let to = new(x, z, was)?;
                if to != was {
                    out.push(((row * self.side() + col) as usize, was, to));
                }
            }
        }
        Ok(out)
    }

    /// The height texels in the rectangle that `new(x, z, now)` changes, `now` and the result in the units of the terrain's
    /// `range`. An error where a height is outside the range the texels cover.
    fn changes(&self, area: [f32; 4], (low, high): (f32, f32), texel: impl Fn(u32, u32) -> u16, new: &impl Fn(f32, f32, f32) -> f32) -> Result<Vec<(usize, u16, u16)>, String> {
        self.changes_with(area, texel, |x, z, was: u16| {
            let now = new(x, z, low + (high - low) * (f32::from(was) / 65535.0));
            let to = ((now - low) / (high - low) * 65535.0).round();
            if !(0.0..=65535.0).contains(&to) {
                return Err(format!("the height {now} at ({x}, {z}) is outside the terrain's range {low} to {high}"));
            }
            Ok(to as u16)
        })
    }
}

fn texel_at(view: &View, col: u32, row: u32) -> u64 {
    view.memory + u64::from(row) * u64::from(view.pitch) + u64::from(col) * u64::from(view.stride)
}

/// A loaded tile's texels, found readable once: for use within one step between frames, in which the tile stays.
struct Texels<T> {
    view: View,
    texel: PhantomData<T>,
}

impl<T: Texel> Texels<T> {
    fn of(tile: &Tile) -> Result<Self, String> {
        let view = tile.resource.view(0).ok_or("a tile has no view")?;
        let whole = view.height > 0
            && u64::from(view.stride) == T::SIZE
            && readable_by_the_game(view.memory, u64::from(view.height - 1) * u64::from(view.pitch) + u64::from(view.width) * u64::from(view.stride));
        if whole { Ok(Texels { view, texel: PhantomData }) } else { Err("a tile's texels could not be read".into()) }
    }

    fn get(&self, col: u32, row: u32) -> T {
        assert!(col < self.view.width && row < self.view.height);
        let _game = as_the_game();
        // SAFETY: a texel of the tile, whose memory was found readable.
        unsafe { T::read(texel_at(&self.view, col, row)) }
    }

    /// Row after row.
    fn all(&self) -> Vec<T> {
        (0..self.view.height).flat_map(|row| (0..self.view.width).map(move |col| self.get(col, row))).collect()
    }

    fn count(&self) -> usize {
        self.view.width as usize * self.view.height as usize
    }
}

impl<K: Kind> TileEdit<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The tiles edited.
    pub fn tiles(&self) -> impl Iterator<Item = (&Place, &Edited<K::Texel>)> {
        self.tiles.iter()
    }

    /// How many changes there were, undoing one too.
    pub fn edits(&self) -> usize {
        self.edits
    }

    /// Where the edited ground is: the field and the cell of each edited tile that has no finer edited one below it.
    pub fn areas(&self) -> Vec<(String, [f32; 4])> {
        let above: HashSet<Place> = self.tiles.keys().filter(|p| p.1 > 0).map(|p| (p.0.clone(), p.1 - 1, p.2 >> 2)).collect();
        let cell = |g: &Grid| [g.center[0] - g.size * 0.5, g.center[1] - g.size * 0.5, g.center[0] + g.size * 0.5, g.center[1] + g.size * 0.5];
        self.tiles.iter().filter(|(p, _)| !above.contains(p)).map(|(p, e)| (p.0.clone(), cell(&e.grid))).collect()
    }

    /// Gives the edited tiles the game has loaded again their heights back. Every frame, before anything reads the heights.
    pub fn keep(&mut self, tree: &TileTree) -> Result<(), String> {
        if self.tiles.is_empty() {
            return Ok(());
        }
        let field = crate::profile::libs::phive::static_compound::field();
        let mut again = Vec::new();
        // The deepest first: finding a tile finds those above it.
        let mut found: HashMap<(u32, u32), Tile> = HashMap::new();
        for (place, edited) in self.tiles.iter().rev().filter(|(p, _)| Some(&p.0) == field.as_ref()) {
            if !found.contains_key(&(place.1, place.2)) {
                let Some(at) = tree.tile_at(edited.grid.center[0], edited.grid.center[1]) else { continue };
                found.extend(tree.tiles_above(&at).into_iter().chain([at]).filter_map(|t| Some(((t.level, t.index), K::of(tree, &t)?))));
            }
            let Some(tile) = found.get(&(place.1, place.2)).cloned() else { continue };
            let Some(texels) = Texels::<K::Texel>::of(&tile).ok().filter(|t| t.count() == edited.texels.len()) else { continue };
            if edited.loaded_again(&texels) {
                write_texels(tree, &tile, &texels.view, edited.texels.iter().copied().enumerate());
                again.push(tile);
            }
        }
        for place in std::mem::take(&mut self.waiting) {
            let Some(tile) = self.tiles.get(&place).filter(|_| Some(&place.0) == field.as_ref()).and_then(|e| e.loaded::<K>(tree, &place)) else { continue };
            if K::retry(tree, &tile)? {
                self.waiting.insert(place);
            }
        }
        if again.is_empty() { Ok(()) } else { self.refresh(tree, &again) }
    }

    /// The texels as they are now go into the mod's files: the game may load them from there.
    pub fn staged(&mut self) {
        for e in self.tiles.values_mut().filter(|e| e.files.iter().all(|(file, _)| *file != e.texels)) {
            e.files.push((e.texels.clone(), None));
        }
    }

    /// Changes the samples in the rectangle [x0, z0, x1, z1] (world units): in every tile that holds some, the border samples of
    /// neighbours too, and in the finer tiles that are not loaded, for when they are. `changes` gives, for a tile's grid and its
    /// texels, which ones change (which one, what it was, what it becomes). `undo` keeps what is overwritten (the first value of
    /// a texel stays through later changes). Returns how many texels were written.
    pub fn set_with(
        &mut self,
        area: [f32; 4],
        changes: impl Fn(&Grid, &dyn Fn(u32, u32) -> K::Texel) -> Result<Vec<(usize, K::Texel, K::Texel)>, String>,
        undo: &mut TileUndo<K::Texel>,
    ) -> Result<usize, String> {
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
        let (loaded, unloaded) = self.with_finer(&tree, Self::tiles_in(&tree, area)?, area)?;
        let mut writes: Vec<(Place, Vec<(usize, K::Texel, K::Texel)>, Option<(Tile, Texels<K::Texel>)>)> = Vec::new();
        for tile in loaded {
            let texels = Texels::<K::Texel>::of(&tile)?;
            let out = changes(&Grid::of(&tile, &texels.view), &|col, row| texels.get(col, row))?;
            writes.push((place_of(&tile)?, out, Some((tile, texels))));
        }
        for place in unloaded {
            let Some(e) = self.tiles.get(&place).or_else(|| self.read.get(&place)?.as_ref()) else { continue };
            let out = changes(&e.grid, &|col, row| e.texels[(row * e.grid.side() + col) as usize])?;
            writes.push((place, out, None));
        }
        let mut total = 0;
        for (place, out, tile) in writes.into_iter().filter(|w| !w.1.is_empty()) {
            if !self.tiles.contains_key(&place) {
                let read = self.read.remove(&place).flatten();
                let Some(edited) = tile.as_ref().map(|(tile, texels)| Edited::new(tile, texels)).or(read) else { continue };
                self.tiles.insert(place.clone(), edited);
            }
            let Some(edited) = self.tiles.get_mut(&place) else { continue };
            if let Some((tile, texels)) = &tile {
                write_texels(&tree, tile, &texels.view, out.iter().map(|&(i, _, texel)| (i, texel)));
            }
            out.iter().for_each(|&(i, _, texel)| edited.texels[i] = texel);
            edited.tell_apart();
            let kept = undo.tiles.entry(place).or_default();
            out.iter().for_each(|&(i, was, _)| {
                kept.entry(i).or_insert(was);
            });
            total += out.len();
        }
        self.edits += usize::from(total > 0);
        Ok(total)
    }

    /// `tiles` with the loaded ones below them, and the places of the ones below that are not loaded, down to the finest the
    /// terrain has, which are read from their files: all those with texels in the rectangle.
    fn with_finer(&mut self, tree: &TileTree, mut tiles: Vec<Tile>, area: [f32; 4]) -> Result<(Vec<Tile>, Vec<Place>), String> {
        let field = crate::profile::libs::phive::static_compound::field().ok_or("the game's current field is not known")?;
        let mut loaded: HashSet<(u32, u32)> = tiles.iter().map(|t| (t.level, t.index)).collect();
        let mut from = Vec::new();
        for t in &tiles {
            from.push((t.level, t.index, Grid::of(t, &Texels::<K::Texel>::of(t)?.view)));
        }
        let mut unloaded = Vec::new();
        while let Some((level, index, grid)) = from.pop() {
            for q in 0..4 {
                let (at, grid) = ((level + 1, index << 2 | q), grid.quarter(q));
                if loaded.contains(&at) || !grid.meets(area) {
                    continue;
                }
                if let Some(tile) = loaded_at::<K>(tree, grid.center, at) {
                    loaded.insert(at);
                    tiles.push(tile);
                } else {
                    let place = (field.clone(), at.0, at.1);
                    if !self.tiles.contains_key(&place) {
                        let read = self.read.entry(place.clone()).or_insert_with(|| {
                            Some(Edited::with(grid, K::decode(tree, &K::file_of(&place)?, &grid).ok()?))
                        });
                        if read.is_none() {
                            continue;
                        }
                    }
                    unloaded.push(place);
                }
                from.push((at.0, at.1, grid));
            }
        }
        Ok((tiles, unloaded))
    }

    /// Puts back what `undo` overwrote, in the tiles that are loaded now and in the others for when they are; `refresh_tiles`
    /// makes what is derived again.
    pub fn restore(&mut self, undo: &TileUndo<K::Texel>) -> Result<(), String> {
        self.edits += 1;
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
        let field = crate::profile::libs::phive::static_compound::field();
        for (place, was) in &undo.tiles {
            let Some(edited) = self.tiles.get_mut(place) else { continue };
            was.iter().for_each(|(&i, &texel)| edited.texels[i] = texel);
            edited.tell_apart();
            let Some(tile) = edited.loaded::<K>(&tree, place).filter(|_| Some(&place.0) == field.as_ref()) else { continue };
            let view = tile.resource.view(0).ok_or("a tile has no view")?;
            write_texels(&tree, &tile, &view, was.iter().map(|(&i, &t)| (i, t)));
        }
        Ok(())
    }

    /// Makes what the game derives from the texels of the tiles `undo` holds again, where they are loaded.
    pub fn refresh_tiles(&mut self, undo: &TileUndo<K::Texel>) -> Result<(), String> {
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
        let field = crate::profile::libs::phive::static_compound::field();
        let tiles: Vec<Tile> =
            undo.tiles.keys().filter(|p| Some(&p.0) == field.as_ref()).filter_map(|p| self.tiles.get(p)?.loaded::<K>(&tree, p)).collect();
        self.refresh(&tree, &tiles)
    }

    fn refresh(&mut self, tree: &TileTree, tiles: &[Tile]) -> Result<(), String> {
        for tile in K::refresh(tree, tiles)? {
            self.waiting.insert(place_of(&tile)?);
        }
        Ok(())
    }

    /// The tiles that hold samples of the rectangle: the finest loaded tile at each of a grid of points, and the neighbours
    /// that share their borders. The grid is as fine as half the smallest tile found, so no tile is stepped over.
    fn tiles_in(tree: &TileTree, area: [f32; 4]) -> Result<Vec<Tile>, String> {
        let mut found: BTreeMap<u64, Tile> = BTreeMap::new();
        let mut grid = (area[2] - area[0]).max(area[3] - area[1]);
        loop {
            let across = |from: f32, to: f32| (0..=((to - from) / grid).ceil().max(1.0) as u32).map(move |i| (from + i as f32 * grid).min(to));
            for z in across(area[1], area[3]) {
                for x in across(area[0], area[2]) {
                    if let Some(tile) = tree.tile_at(x, z) {
                        found.insert(tile.entry, tile);
                    }
                }
            }
            let smallest = found.values().map(|t| t.size).fold(f32::MAX, f32::min);
            if found.is_empty() || grid <= smallest * 0.5 {
                break;
            }
            grid = smallest * 0.5;
        }
        if found.is_empty() {
            return Err("no terrain tile is loaded there".into());
        }
        // A sample within two spacings of a tile's edge is in the next tile too.
        let mut all = found.clone();
        for tile in found.values() {
            for dx in [-1.0f32, 0.0, 1.0] {
                for dz in [-1.0f32, 0.0, 1.0] {
                    if let Some(n) = tree.tile_at(tile.center[0] + dx * tile.size * 0.75, tile.center[1] + dz * tile.size * 0.75) {
                        all.insert(n.entry, n);
                    }
                }
            }
        }
        // The tiles above them hold the same ground coarser, which the terrain is drawn from at a distance.
        for tile in all.clone().values() {
            for above in tree.tiles_above(tile) {
                all.insert(above.entry, above);
            }
        }
        Ok(all.into_values().filter_map(|t| K::of(tree, &t)).collect())
    }
}

impl TileEdit<HeightKind> {
    /// How the ground of `field` differs from the game's in the rectangle.
    pub fn changed_in(&self, field: &str, area: [f32; 4]) -> Result<Changed<'_>, String> {
        let (low, high) = TileTree::current().and_then(|t| t.range()).ok_or("the terrain's height range could not be read")?;
        let mut tiles: Vec<&Edited<u16>> = self.tiles.iter().filter(|(p, e)| p.0 == field && e.grid.meets(area)).map(|(_, e)| e).collect();
        tiles.sort_by(|a, b| a.grid.size.total_cmp(&b.grid.size));
        Ok(Changed { tiles, step: (high - low) / 65535.0 })
    }

    /// Sets the height of every sample in the rectangle [x0, z0, x1, z1] (world units) to `new(x, z, now)`, where `now` is
    /// the height there now (see `set_with` for which samples). Nothing is written if some height is outside the range the
    /// tree's texels cover.
    pub fn set_region(&mut self, area: [f32; 4], new: impl Fn(f32, f32, f32) -> f32, undo: &mut Undo) -> Result<usize, String> {
        let range = TileTree::current().and_then(|t| t.range()).ok_or("the terrain's height range could not be read")?;
        self.set_with(area, |grid, texel| grid.changes(area, range, texel, &new), undo)
    }
}

/// Makes what the game derives from the tiles' texels again: the pyramid of each tile (decoded by the game from the tile as
/// its tool would encode it), and its range, and that of the tiles above it, and the normal maps (the game renders them
/// again). Returns the tiles whose normal map the game has no record of yet.
fn refresh(tree: &TileTree, tiles: &[Tile]) -> Result<Vec<Tile>, String> {
    let codec = tree.height_map_resource().ok_or("the height map resource type was not found")?;
    let mut ranges = Vec::new();
    for tile in tiles {
        let (low, high) = refresh_tile(codec, tile)?;
        codec.set_range(tile.entry, low, high).ok_or("a tile's range could not be set")?;
        ranges.push((tile, low, high));
    }
    // The tiles above keep the range of what they hold.
    for (tile, low, high) in ranges {
        for above in tree.tiles_above(tile) {
            let (l, h) = codec.range(above.entry).ok_or("a tile's range could not be read")?;
            codec.set_range(above.entry, l.min(low), h.max(high)).ok_or("a tile's range could not be set")?;
        }
    }
    // The game renders the normal map of a tile from its heights when the tile is loaded: asked to again.
    let mut waiting = Vec::new();
    for tile in tiles {
        if normal_map::render_again(tree, tile)? == Queued::NoRecord {
            waiting.push(*tile);
        }
    }
    Ok(waiting)
}

/// Makes the pyramid of `tile` again, and returns the range of its texels as fractions of the tree's range.
fn refresh_tile(codec: HeightMapResource, tile: &Tile) -> Result<(f32, f32), String> {
    let texels = Texels::<u16>::of(tile)?;
    let (view, heights) = (&texels.view, texels.all());
    let (side, border) = (view.inner_width, (view.width - view.inner_width) / 2);
    let decoded = codec.decode(&codec.encode(&heights, side, border)?, side, border)?;
    for (l, level) in decoded.pyramid.iter().enumerate() {
        let v = tile.resource.view(l as u32 + 1).ok_or("a tile has no pyramid level")?;
        let row = (v.width * v.stride) as usize;
        let _game = as_the_game();
        for (r, bytes) in level.chunks_exact(row).enumerate() {
            // SAFETY: the level's memory in the game's texture memory, as many rows as it has.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (v.memory + r as u64 * u64::from(v.pitch)) as *mut u8, row) };
        }
    }
    let (lowest, highest) = (heights.iter().min().copied().unwrap_or(0), heights.iter().max().copied().unwrap_or(0));
    Ok((f32::from(lowest) / 65535.0, f32::from(highest) / 65535.0))
}

#[cfg(test)]
mod tests {
    use super::{Changed, Edited, Grid};

    const TILE: Grid = Grid { center: [100.0, -300.0], size: 64.0, inner: 16, border: 2 };

    /// A cell's quarters cover it, each with a sample wherever the cell has one.
    #[test]
    fn quarters() {
        for q in 0..4u32 {
            let part = TILE.quarter(q);
            assert_eq!((part.size, part.spacing()), (32.0, 2.0));
            let first = part.position(part.border, part.border);
            let side = |k: usize| f32::from(q >> k & 1 != 0) * 32.0;
            assert_eq!(first, [68.0 + side(0), -332.0 + side(1)]);
            let whole = TILE.position(TILE.border + (side(0) / 4.0) as u32, TILE.border + (side(1) / 4.0) as u32);
            assert_eq!(first, whole);
        }
    }

    /// Only the samples in the rectangle change, the border's too.
    #[test]
    fn changes_in_the_rectangle() {
        let flat = |_, _| 32768;
        let up = |_: f32, _: f32, now: f32| now + 1.0;
        let out = TILE.changes([60.0, -340.0, 72.0, -332.0], (0.0, 100.0), flat, &up).unwrap();
        // Columns at 60, 64 (the border), 68 and 72; rows at -340, -336 (the border) and -332.
        assert_eq!(out.len(), 12);
        assert_eq!(out[0], (0, 32768, 33423));
        assert!(TILE.meets([50.0, -300.0, 60.0, -290.0]) && !TILE.meets([50.0, -300.0, 59.0, -290.0]));
        assert!(TILE.changes([68.0, -332.0, 72.0, -328.0], (0.0, 100.0), flat, &|_, _, _| 101.0).is_err());
    }

    #[test]
    fn a_bump_between_the_corners() {
        // 8 m, a texel each 0.5 m; the middle one is 1 m higher.
        let grid = Grid { center: [4.0, 4.0], size: 8.0, inner: 16, border: 2 };
        let mut edited = Edited::<u16>::with(grid, vec![100; 400]);
        edited.texels[10 * 20 + 10] = 110;
        let changed = Changed { tiles: vec![&edited], step: 0.1 };
        assert_eq!((changed.at(4.0, 4.0), changed.at(1.0, 1.0)), (1.0, 0.0));
        assert!(changed.bends_in([[0.0, 0.0], [8.0, 0.0], [0.0, 8.0]], 0.5));
        assert!(changed.bends_in([[0.0, 0.0], [0.0, 8.0], [8.0, 0.0]], 0.5));
        assert!(!changed.bends_in([[0.0, 0.0], [8.0, 0.0], [0.0, 8.0]], 1.5));
        assert!(!changed.bends_in([[0.0, 0.0], [3.0, 0.0], [0.0, 3.0]], 0.05));
        // The whole ground raised by the same: moving the corners does it.
        edited.texels.fill(110);
        assert!(!Changed { tiles: vec![&edited], step: 0.1 }.bends_in([[1.0, 1.0], [7.0, 1.0], [1.0, 7.0]], 0.05));
    }
}
