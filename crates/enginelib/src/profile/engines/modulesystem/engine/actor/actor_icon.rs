// The picture of an actor type: the one the game's own UI keeps for it (UI/Tex/LinkHouse for house pieces, UI/Tex/Icon for
// items, weapons and armour, the picture book's for creatures, the character directory's for characters), decoded on a
// worker thread the first time one is asked for and handed to the workspace's image store. Types the UI has no picture for
// have none.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use crate::profile::engines::modulesystem::ares::zs_dic::ZsDic;
use crate::profile::libs::agl::common::texture_data::TextureFile;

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
    let zs = ZsDic::of(romfs).ok()?;
    let file = candidates(name).iter().find_map(|path| zs.shipped(path).ok()?)?;
    let (w, h, rgba) = TextureFile::read(file).ok()?.pixels(0, 0)?;
    Some((SIDE, SIDE, fit(w, h, &rgba)))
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
