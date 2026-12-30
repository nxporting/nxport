// A tile's texels: where they are in the world, and reading them from the tile's memory.

use super::*;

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

/// Where a tile's texels are in the world: its centre and side, and the texels it covers, with the border on each side.
#[derive(Clone, Copy)]
pub struct Grid {
    pub(crate) center: [f32; 2],
    pub(crate) size: f32,
    pub(crate) inner: u32,
    pub(crate) border: u32,
}

/// A triangle on the ground (x, z).
pub(crate) struct Triangle {
    corners: [[f32; 2]; 3],
    /// Twice its area, by the way round its corners go.
    twice: f32,
    /// The rectangle around it.
    pub(crate) area: [f32; 4],
}

impl Triangle {
    /// None for one without an area.
    pub(crate) fn new(corners: [[f32; 2]; 3]) -> Option<Self> {
        let [a, b, c] = corners;
        let twice = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        let low: [f32; 2] = std::array::from_fn(|k| a[k].min(b[k]).min(c[k]));
        let high: [f32; 2] = std::array::from_fn(|k| a[k].max(b[k]).max(c[k]));
        (twice != 0.0).then_some(Triangle { corners, twice, area: [low[0], low[1], high[0], high[1]] })
    }

    /// The weights of the second and the third corner at `p`, if it is inside.
    fn weights(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        let [a, b, c] = self.corners;
        let v = ((p[0] - a[0]) * (c[1] - a[1]) - (p[1] - a[1]) * (c[0] - a[0])) / self.twice;
        let w = ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) / self.twice;
        (v >= 0.0 && w >= 0.0 && v + w <= 1.0).then_some([v, w])
    }
}

impl Grid {
    pub(super) fn of(tile: &Tile, view: &View) -> Self {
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

    /// The texels in the triangle: where each is, and its weights of the second and the third corner.
    pub(crate) fn inside<'a>(&'a self, triangle: &'a Triangle) -> impl Iterator<Item = ([f32; 2], [f32; 2])> + 'a {
        let [first, end] = self.texels_in(triangle.area);
        (first[1]..end[1])
            .flat_map(move |row| (first[0]..end[0]).map(move |col| self.position(col, row)))
            .filter_map(|p| Some((p, triangle.weights(p)?)))
    }

    /// The cell of quarter `q` (bit 0 the side of larger x, bit 1 of larger z), whose tile has as many texels.
    pub(super) fn quarter(&self, q: u32) -> Grid {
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
    pub(super) fn changes(&self, area: [f32; 4], (low, high): (f32, f32), texel: impl Fn(u32, u32) -> u16, new: &impl Fn(f32, f32, f32) -> f32) -> Result<Vec<(usize, u16, u16)>, String> {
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

pub(super) fn texel_at(view: &View, col: u32, row: u32) -> u64 {
    view.memory + u64::from(row) * u64::from(view.pitch) + u64::from(col) * u64::from(view.stride)
}

/// A loaded tile's texels, found readable once: for use within one step between frames, in which the tile stays.
pub(super) struct Texels<T> {
    pub(super) view: View,
    pub(super) texel: PhantomData<T>,
}

impl<T: Texel> Texels<T> {
    pub(super) fn of(tile: &Tile) -> Result<Self, String> {
        let view = tile.resource.view(0).ok_or("a tile has no view")?;
        let whole = view.height > 0
            && u64::from(view.stride) == T::SIZE
            && readable_by_the_game(view.memory, u64::from(view.height - 1) * u64::from(view.pitch) + u64::from(view.width) * u64::from(view.stride));
        if whole { Ok(Texels { view, texel: PhantomData }) } else { Err("a tile's texels could not be read".into()) }
    }

    pub(super) fn get(&self, col: u32, row: u32) -> T {
        assert!(col < self.view.width && row < self.view.height);
        let _game = as_the_game();
        // SAFETY: a texel of the tile, whose memory was found readable.
        unsafe { T::read(texel_at(&self.view, col, row)) }
    }

    /// Row after row.
    pub(super) fn all(&self) -> Vec<T> {
        (0..self.view.height).flat_map(|row| (0..self.view.width).map(move |col| self.get(col, row))).collect()
    }

    pub(super) fn count(&self) -> usize {
        self.view.width as usize * self.view.height as usize
    }
}
