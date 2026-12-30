// The games' texture files as surfaces to be read and put back: TexToGo's (.txtg, "6PK0") and BNTX (.bntx) with one 2D
// texture in it. Everything but the surfaces' texels stays as it is in the file. The game hands these files to the GPU as
// they are and has no code that gives their pixels, which taking a picture out and putting one in need.

pub mod block_codec;

use self::block_codec::Codec;
use crate::nvn::layout::block_linear_offset;

/// Bytes of a GOB's row, rows of a GOB, and the most GOBs a block is high.
const GOB: (usize, usize) = (64, 8);
const MOST_GOBS: usize = 16;

const TXTG_MAGIC: &[u8; 4] = b"6PK0";
/// Where the .txtg header has its fields.
const TXTG_SIZE: usize = 8;
const TXTG_LEVELS: usize = 0xe;
const TXTG_FORMAT: usize = 0x3c;
const ZSTD_LEVEL: i32 = 19;

/// ASTC's block sizes, in the order of BNTX's format numbers.
const ASTC: [(usize, usize); 14] = [(4, 4), (5, 4), (5, 5), (6, 5), (6, 6), (8, 5), (8, 6), (8, 8), (10, 5), (10, 6), (10, 8), (10, 10), (12, 10), (12, 12)];

/// One layer's level.
#[derive(Clone)]
struct Surface {
    layer: usize,
    level: usize,
    /// The surface in the file: its bytes (.txtg: compressed), as they are tiled.
    from: usize,
    to: usize,
}

pub struct TextureFile {
    bytes: Vec<u8>,
    pub width: usize,
    pub height: usize,
    pub layers: usize,
    pub levels: usize,
    pub codec: Codec,
    /// The format as the file numbers it.
    pub format: u32,
    surfaces: Vec<Surface>,
    /// The height in GOBs of level 0's blocks (BNTX has it; .txtg: by the rule).
    gobs: Option<usize>,
    txtg: bool,
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?).into())
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn u64_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?) as usize)
}

/// How a surface of `w` x `h` pixels is tiled.
struct Tiling {
    cols: usize,
    rows: usize,
    pitch: usize,
    gobs: usize,
    bytes: usize,
}

impl Tiling {
    fn new(codec: Codec, w: usize, h: usize, level0_gobs: Option<usize>) -> Tiling {
        let (bw, bh) = codec.block();
        let (cols, rows) = (w.div_ceil(bw), h.div_ceil(bh));
        // The highest blocks, up to the first level's, that the rows fill more than half of.
        let mut gobs = level0_gobs.unwrap_or(MOST_GOBS);
        while gobs > 1 && rows <= gobs / 2 * GOB.1 {
            gobs /= 2;
        }
        Tiling { cols, rows, pitch: (cols * codec.bytes()).next_multiple_of(GOB.0), gobs, bytes: codec.bytes() }
    }

    fn at(&self, col: usize, row: usize) -> usize {
        block_linear_offset(col * self.bytes, row, self.pitch, self.gobs)
    }

    /// Bytes up to the end of the last block used.
    fn used(&self) -> usize {
        (0..self.rows).flat_map(|y| (0..self.cols).map(move |x| self.at(x, y))).max().map_or(0, |o| o + self.bytes)
    }

    fn untile(&self, tiled: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(self.cols * self.rows * self.bytes);
        for y in 0..self.rows {
            for x in 0..self.cols {
                let at = self.at(x, y);
                out.extend_from_slice(tiled.get(at..at + self.bytes)?);
            }
        }
        Some(out)
    }

    /// Puts blocks in rows over a tiled surface.
    fn tile(&self, blocks: &[u8], tiled: &mut [u8]) -> Option<()> {
        for (i, block) in blocks.chunks_exact(self.bytes).enumerate() {
            let at = self.at(i % self.cols, i / self.cols);
            tiled.get_mut(at..at + self.bytes)?.copy_from_slice(block);
        }
        Some(())
    }
}

fn level_size(w: usize, h: usize, level: usize) -> (usize, usize) {
    ((w >> level).max(1), (h >> level).max(1))
}

impl TextureFile {
    pub fn read(bytes: Vec<u8>) -> Result<TextureFile, String> {
        if bytes.get(4..8) == Some(TXTG_MAGIC) {
            Self::read_txtg(bytes)
        } else if bytes.starts_with(b"BNTX") {
            Self::read_bntx(bytes)
        } else {
            Err("not a texture file".to_string())
        }
    }

    fn read_txtg(bytes: Vec<u8>) -> Result<TextureFile, String> {
        const SHORT: &str = "the file ends too early";
        let half = |at| u16_at(&bytes, at).ok_or(SHORT);
        let (header, width, height, layers) = (half(0)?, half(TXTG_SIZE)?, half(TXTG_SIZE + 2)?, half(TXTG_SIZE + 4)?);
        let (levels, format) = (*bytes.get(TXTG_LEVELS).ok_or(SHORT)? as usize, half(TXTG_FORMAT)?);
        let count = layers * levels;
        let mut at = header + 12 * count;
        let mut surfaces = Vec::new();
        for i in 0..count {
            let record = header + 4 * i;
            let size = u32_at(&bytes, header + 4 * count + 8 * i).ok_or(SHORT)?;
            let to = at + size;
            surfaces.push(Surface { layer: half(record)?, level: *bytes.get(record + 2).ok_or(SHORT)? as usize, from: at, to });
            at = to;
        }
        if at > bytes.len() || surfaces.is_empty() {
            return Err(SHORT.to_string());
        }
        let mut file = TextureFile { bytes, width, height, layers, levels, codec: Codec::Rgba8, format: format as u32, surfaces, gobs: None, txtg: true };
        file.codec = match format >> 8 {
            1 => file.astc_block().ok_or("the size of its ASTC blocks could not be told")?,
            2 | 3 => Codec::Bc1,
            5 => Codec::Bc3,
            6 => Codec::Bc4,
            7 => Codec::Bc5,
            0xa => Codec::Rgba8,
            0xb => Codec::Rg8,
            0xc => Codec::R8,
            _ => return Err(format!("format {format:#x} is not known")),
        };
        Ok(file)
    }

    /// The ASTC block size with which every level has the size it has: the file does not say it elsewhere.
    fn astc_block(&self) -> Option<Codec> {
        let sizes: Vec<(usize, usize)> = self.surfaces.iter().filter(|s| s.layer == 0).map(|s| Some((s.level, self.tiled(s)?.len()))).collect::<Option<_>>()?;
        ASTC.iter().map(|&(w, h)| Codec::Astc(w, h)).find(|&codec| {
            sizes.iter().all(|&(level, size)| {
                let (w, h) = level_size(self.width, self.height, level);
                Tiling::new(codec, w, h, None).used() == size
            })
        })
    }

    fn read_bntx(bytes: Vec<u8>) -> Result<TextureFile, String> {
        const SHORT: &str = "the file ends too early";
        let mut infos = bytes.windows(4).enumerate().filter(|(i, w)| i % 8 == 0 && *w == b"BRTI").map(|(i, _)| i);
        let info = infos.next().ok_or("it has no texture")?;
        if infos.next().is_some() {
            return Err("it has more than one texture".to_string());
        }
        let int = |at: usize| u32_at(&bytes, info + at).ok_or(SHORT);
        let (format, width, height, depth, layers) = (int(0x1c)?, int(0x24)?, int(0x28)?, int(0x2c)?, int(0x30)?);
        let (tile_mode, levels) = (u16_at(&bytes, info + 0x12).ok_or(SHORT)?, u16_at(&bytes, info + 0x16).ok_or(SHORT)?);
        if depth > 1 || layers > 1 || tile_mode != 0 {
            return Err("only 2D textures of one layer are read".to_string());
        }
        let codec = match format >> 8 {
            0x02 => Codec::R8,
            0x09 => Codec::Rg8,
            0x0b => Codec::Rgba8,
            0x15 if format & 0xff == 5 => Codec::Rgba16F,
            0x1a => Codec::Bc1,
            0x1c => Codec::Bc3,
            0x1d => Codec::Bc4,
            0x1e => Codec::Bc5,
            0x20 => Codec::Bc7,
            f @ 0x2d..=0x3a => Codec::Astc(ASTC[f - 0x2d].0, ASTC[f - 0x2d].1),
            _ => return Err(format!("format {format:#x} is not known")),
        };
        let gobs = 1usize << (int(0x34)? & 7).min(4);
        let table = u64_at(&bytes, info + 0x70).ok_or(SHORT)?;
        let surfaces = (0..levels)
            .map(|level| {
                let from = u64_at(&bytes, table + level * 8)?;
                let (w, h) = level_size(width, height, level);
                let to = from + Tiling::new(codec, w, h, Some(gobs)).used();
                (to <= bytes.len()).then_some(Surface { layer: 0, level, from, to })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(SHORT)?;
        Ok(TextureFile { width, height, layers: 1, levels, codec, format: format as u32, surfaces, gobs: Some(gobs), txtg: false, bytes })
    }

    fn tiled(&self, s: &Surface) -> Option<Vec<u8>> {
        let stored = self.bytes.get(s.from..s.to)?;
        if self.txtg { zstd::stream::decode_all(stored).ok() } else { Some(stored.to_vec()) }
    }

    /// A layer's level as RGBA pixels, with its size.
    pub fn pixels(&self, layer: usize, level: usize) -> Option<(usize, usize, Vec<u8>)> {
        let s = self.surfaces.iter().find(|s| (s.layer, s.level) == (layer, level))?;
        let (w, h) = level_size(self.width, self.height, level);
        let blocks = Tiling::new(self.codec, w, h, self.gobs).untile(&self.tiled(s)?)?;
        Some((w, h, self.codec.decode(&blocks, w, h)?))
    }

    /// Makes the RGBA picture `rgba`, of the texture's size, a layer: level 0, and each level after it at half the size.
    pub fn set_layer(&mut self, layer: usize, rgba: &[u8]) -> Result<(), String> {
        if !self.codec.can_encode() {
            return Err(format!("{:?} is not written here", self.codec));
        }
        if rgba.len() != self.width * self.height * 4 {
            return Err(format!("the picture is to have {} x {} pixels", self.width, self.height));
        }
        let mut levels = vec![rgba.to_vec()];
        for level in 1..self.levels {
            let (w, h) = level_size(self.width, self.height, level - 1);
            levels.push(halved(&levels[level - 1], w, h));
        }
        let mut stored: Vec<Vec<u8>> = Vec::new();
        for s in &self.surfaces {
            if s.layer != layer {
                stored.push(self.bytes[s.from..s.to].to_vec());
                continue;
            }
            let (w, h) = level_size(self.width, self.height, s.level);
            let blocks = self.codec.encode(&levels[s.level], w, h).ok_or("the picture could not be encoded")?;
            let mut tiled = self.tiled(s).ok_or("the texture could not be read")?;
            Tiling::new(self.codec, w, h, self.gobs).tile(&blocks, &mut tiled).ok_or("the texture is smaller than its size")?;
            stored.push(if self.txtg { zstd::stream::encode_all(&tiled[..], ZSTD_LEVEL).map_err(|e| e.to_string())? } else { tiled });
        }
        if !self.txtg {
            for (s, data) in self.surfaces.iter().zip(stored) {
                self.bytes[s.from..s.to].copy_from_slice(&data);
            }
            return Ok(());
        }
        // The surfaces follow each other, so a changed size moves those after it.
        let start = self.surfaces[0].from;
        let sizes = start - 8 * self.surfaces.len();
        self.bytes.truncate(start);
        for (i, (s, data)) in self.surfaces.iter_mut().zip(stored).enumerate() {
            self.bytes[sizes + 8 * i..][..4].copy_from_slice(&(data.len() as u32).to_le_bytes());
            s.from = self.bytes.len();
            self.bytes.extend(data);
            s.to = self.bytes.len();
        }
        Ok(())
    }

    pub fn write(&self) -> Vec<u8> {
        self.bytes.clone()
    }
}

/// A picture at half its size, each pixel the mean of four (weighted by how opaque they are).
fn halved(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        for x in 0..nw {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
                let at = ((y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1)) * 4;
                &rgba[at..at + 4]
            });
            let alpha: u32 = four.iter().map(|p| u32::from(p[3])).sum();
            for c in 0..3 {
                let sum: u32 = four.iter().map(|p| u32::from(p[c]) * if alpha == 0 { 1 } else { u32::from(p[3]) }).sum();
                let by = if alpha == 0 { 4 } else { alpha };
                out.push(((sum + by / 2) / by) as u8);
            }
            out.push(((alpha + 2) / 4) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A .txtg of `layers` layers in one colour each.
    fn txtg(w: u16, h: u16, layers: u16, levels: u8, format: u16, codec: Codec) -> Vec<u8> {
        let mut f = vec![0u8; 0x50];
        f[0] = 0x50;
        f[4..8].copy_from_slice(TXTG_MAGIC);
        f[8..10].copy_from_slice(&w.to_le_bytes());
        f[10..12].copy_from_slice(&h.to_le_bytes());
        f[12..14].copy_from_slice(&layers.to_le_bytes());
        f[TXTG_LEVELS] = levels;
        f[TXTG_FORMAT..TXTG_FORMAT + 2].copy_from_slice(&format.to_le_bytes());
        let mut data = Vec::new();
        for level in 0..levels {
            for layer in 0..layers {
                f.extend([layer as u8, 0, level, 1]);
                let (lw, lh) = level_size(w as usize, h as usize, level as usize);
                let tiling = Tiling::new(codec, lw, lh, None);
                let rgba = [40 + 100 * layer as u8, 80, 120, 255].repeat(lw * lh);
                let mut tiled = vec![0; tiling.used()];
                let blocks = if codec.can_encode() { codec.encode(&rgba, lw, lh).unwrap() } else { Vec::new() };
                tiling.tile(&blocks, &mut tiled).unwrap();
                data.push(zstd::stream::encode_all(&tiled[..], 1).unwrap());
            }
        }
        for d in &data {
            f.extend((d.len() as u32).to_le_bytes());
            f.extend(6u32.to_le_bytes());
        }
        f.extend(data.concat());
        f
    }

    #[test]
    fn a_layer_is_replaced_and_the_other_stays() {
        let mut t = TextureFile::read(txtg(100, 60, 2, 7, 0x505, Codec::Bc3)).unwrap();
        let other = t.pixels(0, 3).unwrap();
        t.set_layer(1, &[200u8, 20, 20, 255].repeat(100 * 60)).unwrap();
        let again = TextureFile::read(t.write()).unwrap();
        assert_eq!(again.pixels(0, 3).unwrap(), other);
        for level in 0..7 {
            let (w, h, px) = again.pixels(1, level).unwrap();
            assert_eq!((w, h), level_size(100, 60, level));
            assert!(px.chunks(4).all(|p| p[0].abs_diff(200) < 6 && p[1].abs_diff(20) < 6), "{level}");
        }
        assert!(t.set_layer(0, &[0; 16]).is_err());
    }

    #[test]
    fn astc_block_size_is_told_by_the_sizes() {
        for block in [(4, 4), (8, 5), (8, 8), (12, 12)] {
            let codec = Codec::Astc(block.0, block.1);
            assert_eq!(TextureFile::read(txtg(256, 256, 1, 9, 0x102, codec)).unwrap().codec, codec);
        }
    }

    #[test]
    fn halves_ignore_the_colour_of_nothing() {
        let half = halved(&[[200, 0, 0, 255], [0, 200, 0, 0], [200, 0, 0, 255], [0, 200, 0, 0]].concat(), 2, 2);
        assert_eq!(half, [200, 0, 0, 128]);
    }
}
