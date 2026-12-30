// The picture of an actor type: the one the game's own UI keeps for it (UI/Tex/LinkHouse for house pieces, UI/Tex/Icon for
// items, weapons and armour, the picture book's for creatures, the character directory's for characters), decoded on a
// worker thread the first time one is asked for and handed to the workspace's image store. Types the UI has no picture for
// have none.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

/// Side of the stored picture, in pixels.
const SIDE: u32 = 64;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Reading,
    Missing,
    Ready,
}

static STATES: Mutex<Option<HashMap<String, State>>> = Mutex::new(None);

/// The workspace image key of `actor_type`'s picture, once it is ready; this starts reading it the first time. None while
/// reading and for a type with no icon.
pub fn get(actor_type: &str) -> Option<dear_imgui_rs::texture::ManagedTextureId> {
    let mut states = STATES.lock().unwrap();
    let states = states.get_or_insert_with(HashMap::new);
    match states.get(actor_type) {
        Some(State::Ready) => crate::host::workspace::images::get(&key(actor_type)),
        Some(_) => None,
        None => {
            states.insert(actor_type.to_string(), State::Reading);
            let name = actor_type.to_string();
            std::thread::spawn(move || {
                let state = match read(crate::game::romfs(), &name) {
                    Some((w, h, rgba)) => {
                        crate::host::workspace::images::queue(key(&name), w, h, rgba);
                        State::Ready
                    }
                    None => State::Missing,
                };
                if let Some(states) = STATES.lock().unwrap().as_mut() {
                    states.insert(name, state);
                }
            });
            None
        }
    }
}

fn key(actor_type: &str) -> String {
    format!("actor_icon/{actor_type}")
}

/// The files that may hold an actor type's icon, under the RomFS, best first.
fn candidates(name: &str) -> [String; 5] {
    [
        // Before Icon, which has pictures of some house pieces in shapes they do not have.
        format!("UI/Tex/LinkHouse/{name}.bntx.zs"),
        format!("UI/Tex/Icon/{name}.bntx.zs"),
        format!("UI/Tex/PictureBook/{name}_Icon.bntx.zs"),
        format!("UI/Tex/CharaDirectory/{name}_Icon.bntx.zs"),
        format!("UI/Tex/CharaDirectory/Dm_{name}_Icon.bntx.zs"),
    ]
}

/// The icon of `name` as `SIDE` x `SIDE` RGBA pixels (the picture scaled down to fit, centred, transparent around).
pub fn read(romfs: &Path, name: &str) -> Option<(u32, u32, Vec<u8>)> {
    let file = candidates(name).iter().find_map(|path| std::fs::read(romfs.join(path)).ok())?;
    let (w, h, rgba) = decode(&zstd::stream::decode_all(&file[..]).ok()?)?;
    Some((SIDE, SIDE, fit(w, h, &rgba)))
}

/// The ASTC block size of a BNTX format code (its high byte), if it is ASTC.
fn astc_block(format: u32) -> Option<(usize, usize)> {
    const SIZES: [(usize, usize); 14] =
        [(4, 4), (5, 4), (5, 5), (6, 5), (6, 6), (8, 5), (8, 6), (8, 8), (10, 5), (10, 6), (10, 8), (10, 10), (12, 10), (12, 12)];
    SIZES.get((format >> 8).checked_sub(0x2d)? as usize).copied()
}

/// The first level of the first 2D texture of a BNTX file, ASTC, as RGBA pixels with its size. The layout is the texture
/// info record's (format, size, block height) and the file's block-linear (GOB) tiling.
fn decode(bntx: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let u32_at = |o: usize| Some(u32::from_le_bytes(bntx.get(o..o + 4)?.try_into().ok()?));
    let u64_at = |o: usize| Some(u64::from_le_bytes(bntx.get(o..o + 8)?.try_into().ok()?));
    if bntx.get(..4)? != b"BNTX" {
        return None;
    }
    let info = bntx.windows(4).position(|w| w == b"BRTI")?;
    let (format, width, height) = (u32_at(info + 0x1c)?, u32_at(info + 0x24)? as usize, u32_at(info + 0x28)? as usize);
    let block_height = 1usize << u32_at(info + 0x34)?.min(5);
    let (bw, bh) = astc_block(format)?;
    let data = u64_at(u64_at(info + 0x70)? as usize)? as usize;
    let (cols, rows) = (width.div_ceil(bw), height.div_ceil(bh));
    let pitch = (cols * 16).next_multiple_of(64);
    let tiled = bntx.get(data..)?;
    let mut linear = vec![0u8; cols * rows * 16];
    for y in 0..rows {
        for x in 0..cols {
            let from = crate::nvn::layout::block_linear_offset(x * 16, y, pitch, block_height);
            linear[(y * cols + x) * 16..][..16].copy_from_slice(tiled.get(from..from + 16)?);
        }
    }
    let mut pixels = vec![0u32; width * height];
    texture2ddecoder::decode_astc(&linear, width, height, bw, bh, &mut pixels).ok()?;
    // (Packed as blue, green, red, alpha bytes.)
    let rgba = pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
    Some((width, height, rgba))
}

/// `rgba` (`w` x `h`) averaged down to fit a `SIDE` square, centred.
fn fit(w: usize, h: usize, rgba: &[u8]) -> Vec<u8> {
    let side = SIDE as usize;
    let scale = (w.max(h) as f32 / side as f32).max(1.0);
    let (sw, sh) = (((w as f32 / scale).round() as usize).clamp(1, side), ((h as f32 / scale).round() as usize).clamp(1, side));
    let mut out = vec![0u8; side * side * 4];
    for y in 0..sh {
        for x in 0..sw {
            let (x0, x1) = ((x as f32 * scale) as usize, (((x + 1) as f32 * scale).ceil() as usize).min(w).max((x as f32 * scale) as usize + 1));
            let (y0, y1) = ((y as f32 * scale) as usize, (((y + 1) as f32 * scale).ceil() as usize).min(h).max((y as f32 * scale) as usize + 1));
            // Premultiplied sums, so transparent pixels do not darken the edge.
            let mut sum = [0f32; 4];
            for yy in y0..y1.min(h) {
                for xx in x0..x1.min(w) {
                    let p = &rgba[(yy * w + xx) * 4..][..4];
                    let a = p[3] as f32 / 255.0;
                    sum[0] += p[0] as f32 * a;
                    sum[1] += p[1] as f32 * a;
                    sum[2] += p[2] as f32 * a;
                    sum[3] += a;
                }
            }
            let n = ((y1.min(h) - y0) * (x1.min(w) - x0)).max(1) as f32;
            let at = ((y + (side - sh) / 2) * side + x + (side - sw) / 2) * 4;
            if sum[3] > 0.0 {
                out[at..at + 3].copy_from_slice(&[0, 1, 2].map(|k| (sum[k] / sum[3]).round() as u8));
            }
            out[at + 3] = (sum[3] / n * 255.0).round() as u8;
        }
    }
    out
}
