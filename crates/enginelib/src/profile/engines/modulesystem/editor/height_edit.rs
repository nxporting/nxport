// Editing the terrain's heights live: the tiles of the loaded area keep their heights as 16-bit texels in memory, which the
// game's ground-height query reads and the terrain is drawn from, so a change written there shows at once. A tile's texels
// include a border it shares with its neighbours, so a change is written to every tile that has the sample. What the
// game derives from the texels (the pyramid of highest and lowest heights, the tile's range) is made again by the game's
// own code, from the tile as the game's tool would save it; the normal maps, the game renders again. On the game's main thread,
// between frames.

use crate::guest::memory::read_u8;
use crate::profile::engines::modulesystem::terrain::height_map_resource::HeightMapResource;
use crate::profile::engines::modulesystem::terrain::image_resource::View;
use crate::profile::engines::modulesystem::terrain::normal_map;
use crate::profile::engines::modulesystem::terrain::tile_tree::{Tile, TileTree};
use std::collections::BTreeMap;

/// What a change overwrote: for each tile it wrote, its texels as they were (column, row), to put back.
#[derive(Default)]
pub struct Undo {
    tiles: BTreeMap<u64, (Tile, BTreeMap<(u32, u32), u16>)>,
}

impl Undo {
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }
}

/// The ground height at the world point (x, z) as the loaded tiles hold it (bilinear between texels), and the spacing of the
/// texels there. None where no tile is loaded.
pub fn height_at(tree: &TileTree, x: f32, z: f32) -> Option<(f32, f32)> {
    let (low, high) = tree.range()?;
    let tile = tree.tile_at(x, z)?;
    let view = tile.resource.view(0)?;
    let spacing = tile.size / view.inner_width as f32;
    let border = view.border[0] * view.inner_width as f32;
    let u = ((x - (tile.center[0] - tile.size * 0.5)) / spacing + border).clamp(0.0, (view.width - 1) as f32);
    let v = ((z - (tile.center[1] - tile.size * 0.5)) / spacing + border).clamp(0.0, (view.height - 1) as f32);
    let (c0, r0) = (u.floor() as u32, v.floor() as u32);
    let (c1, r1) = ((c0 + 1).min(view.width - 1), (r0 + 1).min(view.height - 1));
    let (fu, fv) = (u - c0 as f32, v - r0 as f32);
    let at = |c, r| read_texel(&view, c, r).map(f32::from);
    let top = at(c0, r0)? * (1.0 - fu) + at(c1, r0)? * fu;
    let bottom = at(c0, r1)? * (1.0 - fu) + at(c1, r1)? * fu;
    Some((low + (high - low) * (top * (1.0 - fv) + bottom * fv) / 65535.0, spacing))
}

/// `tile` as the loaded tiles have it now (its resource moves when the game loads it again), None where it is not loaded: the
/// tile at its centre or one of those above it.
fn loaded_as(tree: &TileTree, tile: &Tile) -> Option<Tile> {
    let found = tree.tile_at(tile.center[0], tile.center[1])?;
    std::iter::once(found.clone()).chain(tree.tiles_above(&found)).find(|t| t.entry == tile.entry)
}

/// The tiles edited since this was made.
#[derive(Default)]
pub struct HeightEdit {
    tiles: BTreeMap<u64, Tile>,
}

/// A tile's texel at (column, row): where the tile is in the world. x and z of the point it holds.
fn position(tile: &Tile, view: &View, col: u32, row: u32) -> [f32; 2] {
    let spacing = tile.size / view.inner_width as f32;
    let border = view.border[0] * view.inner_width as f32;
    [tile.center[0] - tile.size * 0.5 + (col as f32 - border) * spacing, tile.center[1] - tile.size * 0.5 + (row as f32 - border) * spacing]
}

fn texel_at(view: &View, col: u32, row: u32) -> u64 {
    view.memory + u64::from(row) * u64::from(view.pitch) + u64::from(col) * u64::from(view.stride)
}

fn read_texel(view: &View, col: u32, row: u32) -> Option<u16> {
    let a = texel_at(view, col, row);
    Some(u16::from_le_bytes([read_u8(a)?, read_u8(a + 1)?]))
}

/// The texels of a tile, row after row.
fn texels(view: &View) -> Option<Vec<u16>> {
    let mut all = Vec::with_capacity((view.width * view.height) as usize);
    for row in 0..view.height {
        for col in 0..view.width {
            all.push(read_texel(view, col, row)?);
        }
    }
    Some(all)
}

impl HeightEdit {
    pub fn new() -> Self {
        Self::default()
    }

    /// The tiles edited.
    pub fn tiles(&self) -> impl Iterator<Item = &Tile> {
        self.tiles.values()
    }

    /// Sets the height of every sample in the rectangle [x0, z0, x1, z1] (world units) to `new(x, z, now)`, where `now` is
    /// the height there now: the samples of every tile that holds some, the border samples of neighbours too. Nothing is
    /// written if some height is outside the range the tree's texels cover. Returns how many texels were written.
    pub fn set_region(&mut self, area: [f32; 4], new: impl Fn(f32, f32, f32) -> f32) -> Result<usize, String> {
        self.set_region_undoable(area, new, None)
    }

    /// As `set_region`, keeping in `undo` what it overwrites (the first value of a texel stays through later changes).
    pub fn set_region_undoable(&mut self, area: [f32; 4], new: impl Fn(f32, f32, f32) -> f32, mut undo: Option<&mut Undo>) -> Result<usize, String> {
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
        let (low, high) = tree.range().ok_or("the terrain's height range could not be read")?;
        let tiles = Self::tiles_in(&tree, area)?;
        let mut writes: Vec<(Tile, Vec<(u32, u32, u16, u16)>)> = Vec::new();
        let mut total = 0;
        for tile in tiles {
            let view = tile.resource.view(0).ok_or("a tile has no height view")?;
            let mut out = Vec::new();
            for row in 0..view.height {
                for col in 0..view.width {
                    let [x, z] = position(&tile, &view, col, row);
                    if x < area[0] || x > area[2] || z < area[1] || z > area[3] {
                        continue;
                    }
                    let was = read_texel(&view, col, row).ok_or("a tile's heights could not be read")?;
                    let now = new(x, z, low + (high - low) * (f32::from(was) / 65535.0));
                    let texel = ((now - low) / (high - low) * 65535.0).round();
                    if !(0.0..=65535.0).contains(&texel) {
                        return Err(format!("the height {now} at ({x}, {z}) is outside the terrain's range {low} to {high}"));
                    }
                    if texel as u16 != was {
                        out.push((col, row, was, texel as u16));
                    }
                }
            }
            total += out.len();
            writes.push((tile, out));
        }
        for (tile, out) in writes {
            let view = tile.resource.view(0).ok_or("a tile has no height view")?;
            for &(col, row, was, texel) in &out {
                // SAFETY: a texel of a loaded tile, in the game's texture memory; the game reads it as plain memory.
                unsafe { (texel_at(&view, col, row) as *mut u16).write_unaligned(texel) };
                if let Some(undo) = undo.as_deref_mut() {
                    undo.tiles.entry(tile.entry).or_insert_with(|| (tile.clone(), BTreeMap::new())).1.entry((col, row)).or_insert(was);
                }
            }
            if !out.is_empty() {
                tree.mark_changed(&tile);
                self.tiles.insert(tile.entry, tile);
            }
        }
        Ok(total)
    }

    /// Puts back what `undo` overwrote, in the tiles that are still the ones loaded (a tile the game unloaded since is gone
    /// with its change). Returns how many tiles were put back; `refresh` makes what is derived again.
    pub fn restore(&mut self, undo: &Undo) -> Result<usize, String> {
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
        let mut done = 0;
        for (tile, was) in undo.tiles.values() {
            let Some(now) = loaded_as(&tree, tile) else { continue };
            let view = now.resource.view(0).ok_or("a tile has no height view")?;
            for (&(col, row), &texel) in was {
                // SAFETY: a texel of a loaded tile, in the game's texture memory.
                unsafe { (texel_at(&view, col, row) as *mut u16).write_unaligned(texel) };
            }
            tree.mark_changed(&now);
            self.tiles.insert(now.entry, now);
            done += 1;
        }
        Ok(done)
    }

    /// The tiles `undo` holds.
    pub fn tiles_of(undo: &Undo) -> Vec<Tile> {
        undo.tiles.values().map(|(t, _)| t.clone()).collect()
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
        Ok(all.into_values().collect())
    }

    /// The file the game's tool would write for `tile` as it is now: its heights, encoded.
    pub fn file_of(tile: &Tile) -> Result<Vec<u8>, String> {
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
        let codec = tree.height_map_resource().ok_or("the height map resource type was not found")?;
        let tile = &loaded_as(&tree, tile).ok_or("an edited tile is no longer loaded (move the camera back to it to save)")?;
        let view = tile.resource.view(0).ok_or("a tile has no height view")?;
        let heights = texels(&view).ok_or("a tile's heights could not be read")?;
        codec.encode(&heights, view.inner_width, (view.width - view.inner_width) / 2)
    }

    /// Makes what the game derives from the edited tiles' texels again: the pyramid of each tile (decoded by the game from
    /// the tile as its tool would encode it), and its range, and that of the tiles above it, and the normal maps (the game
    /// renders them again).
    pub fn refresh(&mut self) -> Result<(), String> {
        self.refresh_tiles(&self.tiles.values().cloned().collect::<Vec<_>>())
    }

    /// As `refresh`, for these edited tiles only.
    pub fn refresh_tiles(&self, tiles: &[Tile]) -> Result<(), String> {
        let tree = TileTree::current().ok_or("no terrain is loaded")?;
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
        for tile in tiles {
            normal_map::render_again(&tree, tile)?;
        }
        Ok(())
    }
}

/// Makes the pyramid of `tile` again, and returns the range of its texels as fractions of the tree's range.
fn refresh_tile(codec: HeightMapResource, tile: &Tile) -> Result<(f32, f32), String> {
    let view = tile.resource.view(0).ok_or("a tile has no height view")?;
    let heights = texels(&view).ok_or("a tile's heights could not be read")?;
    let (side, border) = (view.inner_width, (view.width - view.inner_width) / 2);
    let decoded = codec.decode(&codec.encode(&heights, side, border)?, side, border)?;
    for (l, level) in decoded.pyramid.iter().enumerate() {
        let v = tile.resource.view(l as u32 + 1).ok_or("a tile has no pyramid level")?;
        let row = (v.width * v.stride) as usize;
        for (r, bytes) in level.chunks_exact(row).enumerate() {
            // SAFETY: the level's memory in the game's texture memory, as many rows as it has.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (v.memory + r as u64 * u64::from(v.pitch)) as *mut u8, row) };
        }
    }
    let (lowest, highest) = (heights.iter().min().copied().unwrap_or(0), heights.iter().max().copied().unwrap_or(0));
    Ok((f32::from(lowest) / 65535.0, f32::from(highest) / 65535.0))
}
