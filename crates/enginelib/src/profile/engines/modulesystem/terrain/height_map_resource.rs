// HeightMapResource: the resource type of height maps (.hght). Its object, one per game, loads a tile's file: decodes the
// 16-bit heights (each row as the changes along it, in three planes) and the pyramid of (highest, lowest) pairs the game
// culls with, and in the dev tools the other way, encodes them. It also keeps a tile's range of heights, which a node of
// the tile tree holds in 1/16384 units of the range of the whole tree.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::Given;

/// The object of the type, or a copy of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeightMapResource(pub u64);

/// A tile's data as the game decodes a file: the heights (rows of `side + 2 * border` texels, nothing between them), and
/// the levels of the pyramid, one after the other, each a square of (highest, lowest) u16 pairs half the side of the one
/// before.
pub struct Decoded {
    pub heights: Vec<u16>,
    pub pyramid: Vec<Vec<u8>>,
}

/// What the game keeps of a tile's size: the file header has them (side u16 and border byte), the rest of it is not read.
const HEADER_SIZE: usize = 0x20;

impl HeightMapResource {
    /// A copy to work with: the loader makes one for each file it decodes, since the offsets the decode takes are made
    /// for the file's size.
    fn copy(&self) -> Option<Vec<u64>> {
        let at = AT.get()?;
        let mut copy = vec![0u64; at.copy_size / 8];
        // SAFETY: the type's own method, which fills the buffer given and returns it.
        let r = unsafe { crate::guest::call(self.method(at.clone_slot)? as usize, &[self.0, copy.as_mut_ptr() as u64]) };
        (r == copy.as_ptr() as u64).then_some(copy)
    }

    /// The code of virtual method `slot` of an object of the type.
    fn method(&self, slot: u64) -> Option<u64> {
        read_u64(read_u64(self.0)? + slot * 8)
    }

    fn header(at: &At, side: u32, border: u32) -> [u8; HEADER_SIZE] {
        let mut header = [0u8; HEADER_SIZE];
        header[at.header_side as usize..][..2].copy_from_slice(&(side as u16).to_le_bytes());
        header[at.header_border as usize] = border as u8;
        header
    }

    /// The decode of a file of tile size `side` and `border`, as the game's loader does it: the offsets of the pyramid
    /// levels made for the size, then the decode into a buffer that has the room.
    pub fn decode(&self, file: &[u8], side: u32, border: u32) -> Result<Decoded, String> {
        let at = AT.get().ok_or("height maps: no addresses")?;
        let n = (side + 2 * border) as usize;
        let levels = (side as f32).log2() as usize;
        if file.len() < 2 * n * n {
            return Err(format!("height file of {} bytes is short for {n} x {n}", file.len()));
        }
        let header = Self::header(at, side, border);
        let mut copy = self.copy().ok_or("height maps: the type's object could not be copied")?;
        let this = HeightMapResource(copy.as_mut_ptr() as u64);
        let mut sizes = [0u32; 2];
        // The pyramid starts after the heights.
        let pyramid_at = 2 * n * n;
        // SAFETY: the type's own methods, on a copy and buffers with the room they need.
        unsafe { crate::guest::call(this.method(at.offsets_slot).ok_or("no offsets method")? as usize, &[this.0, sizes.as_mut_ptr() as u64, header.as_ptr() as u64]) };
        let offsets: Vec<usize> = (0..levels).map(|l| read_u32(this.0 + at.level_offsets + 4 * l as u64).unwrap_or(0) as usize).collect();
        let room = pyramid_at + offsets.iter().copied().max().unwrap_or(0) + (side as usize / 2) * (side as usize / 2) * 4;
        let mut dest = vec![0u8; room];
        let mut src = file.to_vec();
        src.resize(src.len().max(room), 0);
        // SAFETY: as above.
        let ok = unsafe {
            crate::guest::call(
                this.method(at.decode_slot).ok_or("no decode method")? as usize,
                &[this.0, dest.as_mut_ptr() as u64, src.as_ptr() as u64, file.len() as u64, pyramid_at as u64, header.as_ptr() as u64],
            )
        };
        if ok & 1 == 0 {
            return Err("the game's decode failed".into());
        }
        let heights = dest[..2 * n * n].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let pyramid = (0..levels)
            .map(|l| {
                let s = (side as usize) >> (l + 1);
                dest[pyramid_at + offsets[l]..][..s * s * 4].to_vec()
            })
            .collect();
        Ok(Decoded { heights, pyramid })
    }

    /// The file of a tile with `heights` (rows of `side + 2 * border` texels): what the game's tool writes for it, the room
    /// of the pyramid zero.
    pub fn encode(&self, heights: &[u16], side: u32, border: u32) -> Result<Vec<u8>, String> {
        let at = AT.get().ok_or("height maps: no addresses")?;
        let n = (side + 2 * border) as usize;
        if heights.len() != n * n {
            return Err(format!("{} heights for {n} x {n}", heights.len()));
        }
        let header = Self::header(at, side, border);
        let mut copy = self.copy().ok_or("height maps: the type's object could not be copied")?;
        let this = HeightMapResource(copy.as_mut_ptr() as u64);
        let levels = (side as f32).log2() as usize;
        let mut sizes = [0u32; 2];
        // SAFETY: as in decode.
        unsafe { crate::guest::call(this.method(at.offsets_slot).ok_or("no offsets method")? as usize, &[this.0, sizes.as_mut_ptr() as u64, header.as_ptr() as u64]) };
        let pyramid_at = 2 * n * n;
        let tail = sizes[1] as usize;
        let reach = (0..=levels).map(|l| read_u32(this.0 + at.texture_offsets + 4 * l as u64).unwrap_or(0) as usize).max().unwrap_or(0);
        // The tool clears the pyramid's room; the buffer holds all of it.
        let mut out = vec![0u8; pyramid_at + tail.max(reach)];
        // SAFETY: as above.
        let ok = unsafe {
            crate::guest::call(
                this.method(at.encode_slot).ok_or("no encode method")? as usize,
                &[this.0, out.as_mut_ptr() as u64, heights.as_ptr() as u64, 0, pyramid_at as u64, header.as_ptr() as u64],
            )
        };
        if ok & 1 == 0 {
            return Err("the game's encode failed".into());
        }
        out.truncate(pyramid_at + tail);
        Ok(out)
    }

    /// The range of the tile record `entry`, as fractions of the tree's range of heights (lowest, highest).
    pub fn range(&self, entry: u64) -> Option<(f32, f32)> {
        let at = AT.get()?;
        let mut info = [0u32; 16];
        // SAFETY: the type's own getter, filling a record of the size the game's callers give it.
        unsafe { crate::guest::call(self.method(at.range_get_slot)? as usize, &[self.0, info.as_mut_ptr() as u64, entry]) };
        Some((f32::from_bits(info[at.info_low as usize / 4]), f32::from_bits(info[at.info_high as usize / 4])))
    }

    /// Sets the range of the tile record `entry`.
    pub fn set_range(&self, entry: u64, low: f32, high: f32) -> Option<()> {
        let at = AT.get()?;
        let mut info = [0u32; 16];
        info[at.info_low as usize / 4] = low.to_bits();
        info[at.info_high as usize / 4] = high.to_bits();
        // SAFETY: as in range.
        unsafe { crate::guest::call(self.method(at.range_set_slot)? as usize, &[self.0, entry, info.as_ptr() as u64]) };
        Some(())
    }
}

/// Where a version keeps it: the type's methods (indices in its virtual table) and the members the decode and the tool
/// read.
pub struct At {
    /// The method that copies the object into a buffer (and the size the buffer needs), the one that makes the offsets of
    /// the pyramid levels for a file's size, decode, encode, and the getter and setter of a tile's range.
    pub clone_slot: u64,
    pub copy_size: usize,
    pub offsets_slot: u64,
    pub decode_slot: u64,
    pub encode_slot: u64,
    pub range_get_slot: u64,
    pub range_set_slot: u64,
    /// The file's header: where the side (u16) and the border (u8) are.
    pub header_side: u64,
    pub header_border: u64,
    /// In the object: the offsets of the pyramid levels the decode takes, and the ones the tool takes (u32 each).
    pub level_offsets: u64,
    pub texture_offsets: u64,
    /// In the record the range methods take: the lowest and the highest.
    pub info_low: u64,
    pub info_high: u64,
}

pub static AT: Given<At> = Given::new();
