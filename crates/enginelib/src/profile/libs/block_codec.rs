// Pixels to and from the block formats of the games' texture files. Decoding is texture2ddecoder's; the encoders fit a line
// through each block's colours (its principal axis, then least squares) and pick the nearest step on it for each pixel.

/// How texels are stored. Whether colours are sRGB is not kept here: the bytes are taken and given as they are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Codec {
    R8,
    Rg8,
    Rgba8,
    Rgba16F,
    Bc1,
    Bc3,
    Bc4,
    Bc5,
    Bc7,
    Astc(usize, usize),
}

impl Codec {
    /// Width and height of a block in pixels.
    pub fn block(self) -> (usize, usize) {
        match self {
            Codec::R8 | Codec::Rg8 | Codec::Rgba8 | Codec::Rgba16F => (1, 1),
            Codec::Astc(w, h) => (w, h),
            _ => (4, 4),
        }
    }

    /// Bytes of a block.
    pub fn bytes(self) -> usize {
        match self {
            Codec::R8 => 1,
            Codec::Rg8 => 2,
            Codec::Rgba8 => 4,
            Codec::Rgba16F | Codec::Bc1 | Codec::Bc4 => 8,
            _ => 16,
        }
    }

    pub fn can_encode(self) -> bool {
        !matches!(self, Codec::Rgba16F | Codec::Bc7) && !matches!(self, Codec::Astc(w, h) if (w, h) != (4, 4))
    }

    /// `w` x `h` pixels as RGBA bytes, from blocks in rows. One channel shows as grey, two as red and green.
    pub fn decode(self, data: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
        let grey = |r: u8| [r, r, r, 255];
        let flat = |f: &dyn Fn(&[u8]) -> [u8; 4]| Some(data.get(..w * h * self.bytes())?.chunks_exact(self.bytes()).flat_map(f).collect());
        // (texture2ddecoder packs a pixel as blue, green, red, alpha bytes.)
        let blocks = |f: fn(&[u8], usize, usize, &mut [u32]) -> Result<(), &'static str>| {
            let mut out = vec![0u32; w * h];
            f(data, w, h, &mut out).ok()?;
            Some(out.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect::<Vec<u8>>())
        };
        match self {
            Codec::R8 => flat(&|t| grey(t[0])),
            Codec::Rg8 => flat(&|t| [t[0], t[1], 0, 255]),
            Codec::Rgba8 => flat(&|t| [t[0], t[1], t[2], t[3]]),
            Codec::Rgba16F => flat(&|t| [0, 1, 2, 3].map(|c| (half(u16::from_le_bytes([t[c * 2], t[c * 2 + 1]])).clamp(0.0, 1.0) * 255.0).round() as u8)),
            Codec::Bc1 => blocks(texture2ddecoder::decode_bc1a),
            Codec::Bc3 => blocks(texture2ddecoder::decode_bc3),
            Codec::Bc4 => blocks(texture2ddecoder::decode_bc4).map(|p| p.chunks_exact(4).flat_map(|t| grey(t[0])).collect()),
            Codec::Bc5 => blocks(texture2ddecoder::decode_bc5).map(|p| p.chunks_exact(4).flat_map(|t| [t[0], t[1], 0, 255]).collect()),
            Codec::Bc7 => blocks(texture2ddecoder::decode_bc7),
            Codec::Astc(bw, bh) => {
                let mut out = vec![0u32; w * h];
                texture2ddecoder::decode_astc(data, w, h, bw, bh, &mut out).ok()?;
                Some(out.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect())
            }
        }
    }

    /// The blocks, in rows, for `w` x `h` RGBA pixels.
    pub fn encode(self, rgba: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
        if !self.can_encode() || rgba.len() != w * h * 4 {
            return None;
        }
        let pixel = |x: usize, y: usize| -> [u8; 4] { rgba[(y.min(h - 1) * w + x.min(w - 1)) * 4..][..4].try_into().unwrap() };
        let (bw, bh) = self.block();
        let mut out = Vec::with_capacity(w.div_ceil(bw) * h.div_ceil(bh) * self.bytes());
        for y in (0..h).step_by(bh) {
            for x in (0..w).step_by(bw) {
                if (bw, bh) == (1, 1) {
                    out.extend_from_slice(&pixel(x, y)[..self.bytes()]);
                    continue;
                }
                let block: [[u8; 4]; 16] = std::array::from_fn(|i| pixel(x + i % 4, y + i / 4));
                match self {
                    Codec::Bc1 => out.extend(bc1(&block, true)),
                    Codec::Bc3 => {
                        out.extend(bc4(&block.map(|p| p[3])));
                        out.extend(bc1(&block, false));
                    }
                    Codec::Bc4 => out.extend(bc4(&block.map(|p| p[0]))),
                    Codec::Bc5 => {
                        out.extend(bc4(&block.map(|p| p[0])));
                        out.extend(bc4(&block.map(|p| p[1])));
                    }
                    _ => out.extend(astc_4x4(&block)),
                }
            }
        }
        Some(out)
    }
}

fn half(h: u16) -> f32 {
    let (sign, exp, man) = (h >> 15, (h >> 10) & 31, (h & 0x3ff) as f32);
    let v = match exp {
        0 => man * 2f32.powi(-24),
        31 if man == 0.0 => f32::INFINITY,
        31 => 0.0,
        e => (1.0 + man / 1024.0) * 2f32.powi(e as i32 - 15),
    };
    if sign == 1 { -v } else { v }
}

/// The ends of the line through `points` along their principal axis.
fn line<const N: usize>(points: &[[f32; N]]) -> ([f32; N], [f32; N]) {
    let n = points.len().max(1) as f32;
    let mean: [f32; N] = std::array::from_fn(|c| points.iter().map(|p| p[c]).sum::<f32>() / n);
    let mut cov = [[0f32; N]; N];
    for p in points {
        for (i, row) in cov.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v += (p[i] - mean[i]) * (p[j] - mean[j]);
            }
        }
    }
    // Power iteration, from the channel that varies most.
    let most = (0..N).max_by(|&a, &b| cov[a][a].total_cmp(&cov[b][b])).unwrap_or(0);
    let mut axis = cov[most];
    for _ in 0..8 {
        let next: [f32; N] = std::array::from_fn(|i| (0..N).map(|j| cov[i][j] * axis[j]).sum());
        let len = next.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len < 1e-6 {
            return (mean, mean);
        }
        axis = next.map(|v| v / len);
    }
    let along = |p: &[f32; N]| (0..N).map(|c| (p[c] - mean[c]) * axis[c]).sum::<f32>();
    let (lo, hi) = points.iter().map(along).fold((f32::MAX, f32::MIN), |(l, h), t| (l.min(t), h.max(t)));
    let at = |t: f32| std::array::from_fn(|c| (mean[c] + axis[c] * t).clamp(0.0, 255.0));
    (at(lo), at(hi))
}

/// The ends that fit `points` best where each lies at `t` of the way from one to the other.
fn refit<const N: usize>(points: &[[f32; N]], t: &[f32]) -> Option<([f32; N], [f32; N])> {
    let (mut aa, mut ab, mut bb) = (0f32, 0f32, 0f32);
    let (mut pa, mut pb) = ([0f32; N], [0f32; N]);
    for (p, &t) in points.iter().zip(t) {
        let (a, b) = (1.0 - t, t);
        aa += a * a;
        ab += a * b;
        bb += b * b;
        for c in 0..N {
            pa[c] += a * p[c];
            pb[c] += b * p[c];
        }
    }
    let det = aa * bb - ab * ab;
    if det.abs() < 1e-4 {
        return None;
    }
    let solve = |x: f32, y: f32, u: &[f32; N], v: &[f32; N]| std::array::from_fn(|c| ((x * u[c] - y * v[c]) / det).clamp(0.0, 255.0));
    Some((solve(bb, ab, &pa, &pb), solve(aa, ab, &pb, &pa)))
}

fn distance<const N: usize>(a: &[f32; N], b: &[f32; N]) -> f32 {
    (0..N).map(|c| (a[c] - b[c]) * (a[c] - b[c])).sum()
}

/// The index in `palette` nearest to each point, and the error in all.
fn nearest<const N: usize>(points: &[[f32; N]], palette: &[[f32; N]]) -> (Vec<usize>, f32) {
    let mut error = 0.0;
    let picks = points
        .iter()
        .map(|p| {
            let (i, d) = palette.iter().map(|q| distance(p, q)).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            error += d;
            i
        })
        .collect();
    (picks, error)
}

/// A BC1 block; with `cut`, pixels less than half opaque are left out (its mode with three colours and nothing).
fn bc1(block: &[[u8; 4]; 16], cut: bool) -> [u8; 8] {
    let holes = cut && block.iter().any(|p| p[3] < 128);
    let kept: Vec<[f32; 3]> = block.iter().filter(|p| !holes || p[3] >= 128).map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    if kept.is_empty() {
        return [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];
    }
    let pack = |c: [f32; 3]| -> u16 {
        let q = |v: f32, m: f32| (v * m / 255.0).round() as u16;
        q(c[0], 31.0) << 11 | q(c[1], 63.0) << 5 | q(c[2], 31.0)
    };
    let unpack = |v: u16| -> [f32; 3] {
        let (r, g, b) = (v >> 11, (v >> 5) & 63, v & 31);
        [(r << 3 | r >> 2) as f32, (g << 2 | g >> 4) as f32, (b << 3 | b >> 2) as f32]
    };
    // Where each index lies between the two colours.
    let steps: &[f32] = if holes { &[0.0, 1.0, 0.5] } else { &[0.0, 1.0, 1.0 / 3.0, 2.0 / 3.0] };
    let mut best: Option<(f32, u16, u16, Vec<usize>)> = None;
    let mut ends = Some(line(&kept));
    for _ in 0..3 {
        let Some((a, b)) = ends else { break };
        let (a, b) = (pack(a), pack(b));
        let (ca, cb) = (unpack(a), unpack(b));
        let palette: Vec<[f32; 3]> = steps.iter().map(|t| std::array::from_fn(|c| ca[c] + (cb[c] - ca[c]) * t)).collect();
        let (picks, error) = nearest(&kept, &palette);
        ends = refit(&kept, &picks.iter().map(|&i| steps[i]).collect::<Vec<_>>());
        if best.as_ref().is_none_or(|b| error < b.0) {
            best = Some((error, a, b, picks));
        }
    }
    let (_, mut a, mut b, mut picks) = best.unwrap();
    // Four colours take the greater one first, three and nothing the lesser.
    if (a < b) != holes && a != b {
        std::mem::swap(&mut a, &mut b);
        picks.iter_mut().for_each(|i| *i = if holes { [1, 0, 2][*i] } else { [1, 0, 3, 2][*i] });
    }
    if a == b {
        picks.iter_mut().for_each(|i| *i = 0);
    }
    let mut picks = picks.into_iter();
    let bits = block.iter().enumerate().fold(0u32, |bits, (i, p)| {
        let index = if holes && p[3] < 128 { 3 } else { picks.next().unwrap() };
        bits | (index as u32) << (i * 2)
    });
    let mut out = [0; 8];
    out[..2].copy_from_slice(&a.to_le_bytes());
    out[2..4].copy_from_slice(&b.to_le_bytes());
    out[4..].copy_from_slice(&bits.to_le_bytes());
    out
}

/// A BC4 block: eight steps from the greatest value to the least.
fn bc4(values: &[u8; 16]) -> [u8; 8] {
    let (lo, hi) = (*values.iter().min().unwrap(), *values.iter().max().unwrap());
    let mut out = [hi, lo, 0, 0, 0, 0, 0, 0];
    if hi > lo {
        let range = u32::from(hi - lo);
        let bits = values.iter().enumerate().fold(0u64, |bits, (i, &v)| {
            // Index 0 is the greatest, 1 the least, 2 to 7 the steps between from the greatest down.
            let down = (u32::from(hi - v) * 7 + range / 2) / range;
            let index = match down {
                0 => 0,
                7 => 1,
                d => d + 1,
            };
            bits | u64::from(index) << (i * 3)
        });
        out[2..].copy_from_slice(&bits.to_le_bytes()[..6]);
    }
    out
}

/// Bits written from the least significant on.
#[derive(Default)]
struct Bits {
    value: u128,
    at: u32,
}

impl Bits {
    fn put(&mut self, v: u32, count: u32) {
        self.value |= u128::from(v & ((1u32 << count) - 1)) << self.at;
        self.at += count;
    }
}

/// The five trits an eight-bit number stands for (ASTC's integer sequence encoding).
fn trits(t: u32) -> [u32; 5] {
    let bit = |v: u32, i: u32| (v >> i) & 1;
    let (c, t3, t4) = if (t >> 2) & 7 == 7 {
        ((t >> 5) << 2 | (t & 3), 2, 2)
    } else if (t >> 5) & 3 == 3 {
        (t & 31, bit(t, 7), 2)
    } else {
        (t & 31, (t >> 5) & 3, bit(t, 7))
    };
    let (t0, t1, t2) = if c & 3 == 3 {
        (bit(c, 3) << 1 | (bit(c, 2) & !bit(c, 3)), bit(c, 4), 2)
    } else if (c >> 2) & 3 == 3 {
        (c & 3, 2, 2)
    } else {
        (bit(c, 1) << 1 | (bit(c, 0) & !bit(c, 1)), (c >> 2) & 3, bit(c, 4))
    };
    [t0, t1, t2, t3, t4]
}

/// The bits of the trit number after each value, of five.
const TRIT_BITS: [u32; 5] = [2, 2, 1, 2, 1];

/// Writes numbers below 192 (a trit and six bits each) as ASTC does.
fn put_192(bits: &mut Bits, values: &[u32]) {
    for group in values.chunks(5) {
        let wanted: Vec<u32> = group.iter().map(|v| v >> 6).collect();
        let count: u32 = TRIT_BITS[..group.len()].iter().sum();
        let packed = (0..1u32 << count).find(|&t| trits(t)[..group.len()] == wanted[..]).unwrap_or(0);
        let mut at = 0;
        for (v, n) in group.iter().zip(TRIT_BITS) {
            bits.put(v & 63, 6);
            bits.put(packed >> at, n);
            at += n;
        }
    }
}

/// The eight-bit value a number below 192 stands for in ASTC's colours.
fn unquantize_192(v: u32) -> u32 {
    let (trit, low) = (v >> 6, v & 63);
    let a = if low & 1 == 1 { 0x1ff } else { 0 };
    // Bits f e d c b of `low`, as f e d c b 0 0 0 f.
    let b = (low >> 1) << 4 | low >> 5;
    let t = (trit * 5 + b) ^ a;
    (a & 0x80) | (t >> 2)
}

fn quantize_192(v: f32) -> u32 {
    (0..192).min_by_key(|&q| ((unquantize_192(q) as f32 - v).abs() * 16.0) as u32).unwrap()
}

/// How far along a weight of 0 to 7 lies, of 64.
fn weight(w: u32) -> f32 {
    let v = w << 3 | w;
    (v + u32::from(v > 32)) as f32 / 64.0
}

/// An ASTC block of 4 x 4 pixels: one pair of colours, eight steps between them.
fn astc_4x4(block: &[[u8; 4]; 16]) -> [u8; 16] {
    const RGB_DIRECT: u32 = 8;
    const RGBA_DIRECT: u32 = 12;
    /// A 4 x 4 grid of weights of 0 to 7.
    const MODE: u32 = 0x53;
    let opaque = block.iter().all(|p| p[3] == 255);
    let points: Vec<[f32; 4]> = block.iter().map(|p| p.map(f32::from)).collect();
    let store = |c: [f32; 4]| -> ([u32; 4], [f32; 4]) {
        if opaque {
            let q = c.map(|v| v.round() as u32);
            return (q, [q[0] as f32, q[1] as f32, q[2] as f32, 255.0]);
        }
        let q = c.map(quantize_192);
        (q, q.map(|v| unquantize_192(v) as f32))
    };
    let mut best: Option<(f32, [u32; 4], [u32; 4], Vec<usize>, bool)> = None;
    let mut ends = Some(line(&points));
    for _ in 0..3 {
        let Some((a, b)) = ends else { break };
        let ((qa, ca), (qb, cb)) = (store(a), store(b));
        let palette: Vec<[f32; 4]> = (0..8).map(|w| std::array::from_fn(|c| ca[c] + (cb[c] - ca[c]) * weight(w))).collect();
        let (picks, error) = nearest(&points, &palette);
        ends = refit(&points, &picks.iter().map(|&w| weight(w as u32)).collect::<Vec<_>>());
        if best.as_ref().is_none_or(|b| error < b.0) {
            // The second colour is to be the brighter, or the decoder takes the pair for another kind.
            let turned = cb[0] + cb[1] + cb[2] < ca[0] + ca[1] + ca[2];
            best = Some((error, qa, qb, picks, turned));
        }
    }
    let (_, mut a, mut b, mut picks, turned) = best.unwrap();
    if turned {
        std::mem::swap(&mut a, &mut b);
        picks.iter_mut().for_each(|w| *w = 7 - *w);
    }
    let mut bits = Bits::default();
    bits.put(MODE, 11);
    bits.put(0, 2);
    bits.put(if opaque { RGB_DIRECT } else { RGBA_DIRECT }, 4);
    let colours: Vec<u32> = (0..if opaque { 3 } else { 4 }).flat_map(|c| [a[c], b[c]]).collect();
    if opaque {
        colours.iter().for_each(|&v| bits.put(v, 8));
    } else {
        put_192(&mut bits, &colours);
    }
    // The weights run from the other end, their bits turned around.
    let mut weights = Bits::default();
    picks.iter().for_each(|&w| weights.put(w as u32, 3));
    (bits.value | weights.value.reverse_bits()).to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with slopes, an edge and (`alpha`) see-through parts.
    fn picture(w: usize, h: usize, alpha: bool) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let edge = if x > w / 2 { 60 } else { 0 };
                [(x * 180 / w) as u8 + edge, (y * 200 / h) as u8, 90 + edge / 2, if alpha { (y * 255 / (h - 1)) as u8 } else { 255 }]
            })
            .collect()
    }

    /// The mean error of a channel after encoding and decoding.
    fn error(codec: Codec, rgba: &[u8], w: usize, h: usize, channels: usize) -> f64 {
        let back = codec.decode(&codec.encode(rgba, w, h).unwrap(), w, h).unwrap();
        let off: u64 = rgba.chunks(4).zip(back.chunks(4)).flat_map(|(a, b)| (0..channels).map(|c| u64::from(a[c].abs_diff(b[c]))).collect::<Vec<_>>()).sum();
        off as f64 / (w * h * channels) as f64
    }

    #[test]
    fn encoded_close_to_the_picture() {
        for (codec, alpha, channels, most) in [
            (Codec::R8, false, 1, 0.0),
            (Codec::Rg8, false, 2, 0.0),
            (Codec::Rgba8, true, 4, 0.0),
            (Codec::Bc1, false, 3, 3.0),
            (Codec::Bc3, true, 4, 3.0),
            (Codec::Bc4, false, 1, 1.0),
            (Codec::Bc5, false, 2, 1.0),
            (Codec::Astc(4, 4), false, 3, 2.0),
            (Codec::Astc(4, 4), true, 4, 2.5),
        ] {
            let e = error(codec, &picture(64, 48, alpha), 64, 48, channels);
            assert!(e <= most, "{codec:?}: {e}");
        }
    }

    #[test]
    fn one_colour_stays() {
        for codec in [Codec::Bc3, Codec::Astc(4, 4)] {
            let rgba: Vec<u8> = [80u8, 160, 240, 255].repeat(16);
            assert!(error(codec, &rgba, 4, 4, 4) <= 2.0, "{codec:?}");
        }
    }

    #[test]
    fn bc1_keeps_holes() {
        let mut rgba = [200u8, 10, 10, 255].repeat(16);
        rgba[3] = 0;
        let back = Codec::Bc1.decode(&Codec::Bc1.encode(&rgba, 4, 4).unwrap(), 4, 4).unwrap();
        assert_eq!((back[3], back[7]), (0, 255));
    }

    #[test]
    fn a_picture_not_of_whole_blocks() {
        let rgba = picture(13, 7, false);
        for codec in [Codec::Bc1, Codec::Astc(4, 4)] {
            assert_eq!(codec.encode(&rgba, 13, 7).unwrap().len(), 4 * 2 * codec.bytes());
            assert!(error(codec, &rgba, 13, 7, 3) < 8.0);
        }
    }
}
