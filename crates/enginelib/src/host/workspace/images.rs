// Pictures the tools show in their windows: a tool queues RGBA pixels under a key from any thread; each overlay context
// registers them before its frame (a texture belongs to the context it was registered with, and the game's present and
// the workspace's own refresh draw with different contexts), and a tool draws them by key with the context of its frame.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;

use dear_imgui_rs::texture::{ManagedTextureId, OwnedTextureData, TextureFormat};
use dear_imgui_rs::Context;

struct Images {
    /// Every picture queued, kept so a context made later can register it too.
    pixels: Vec<(String, u32, u32, Vec<u8>)>,
    /// Per context (its process-unique id), the pictures it registered.
    registered: HashMap<u64, HashMap<String, ManagedTextureId>>,
}

static IMAGES: Mutex<Option<Images>> = Mutex::new(None);

thread_local! {
    /// The context whose frame this thread is building (set by register, before the frame begins).
    static CURRENT: Cell<u64> = const { Cell::new(0) };
}

/// Queues a picture of `width` x `height` RGBA pixels for `key`.
pub fn queue(key: String, width: u32, height: u32, rgba: Vec<u8>) {
    let mut g = IMAGES.lock().unwrap();
    let images = g.get_or_insert_with(|| Images { pixels: Vec::new(), registered: HashMap::new() });
    images.pixels.push((key, width, height, rgba));
}

/// Lets go of the picture under `key`; each context does before its next frame.
pub fn remove(key: &str) {
    if let Some(images) = IMAGES.lock().unwrap().as_mut() {
        images.pixels.retain(|p| p.0 != key);
    }
}

/// The picture registered under `key` with the context of the frame this thread is building.
pub fn get(key: &str) -> Option<ManagedTextureId> {
    let ctx = CURRENT.with(Cell::get);
    IMAGES.lock().unwrap().as_ref()?.registered.get(&ctx)?.get(key).copied()
}

/// Registers with `ctx` what it has not registered yet, and makes it the context `get` answers for on this thread
/// (before its frame begins).
pub fn register(ctx: &mut Context) {
    let key = ctx.id().get().get();
    CURRENT.with(|c| c.set(key));
    let mut g = IMAGES.lock().unwrap();
    let Some(images) = g.as_mut() else { return };
    let mine = images.registered.entry(key).or_default();
    let kept: std::collections::HashSet<&str> = images.pixels.iter().map(|p| p.0.as_str()).collect();
    mine.retain(|name, id| {
        let keep = kept.contains(name.as_str());
        if !keep {
            let _ = ctx.remove_texture(*id);
        }
        keep
    });
    for (name, w, h, rgba) in &images.pixels {
        if mine.contains_key(name) {
            continue;
        }
        if let Ok(data) = OwnedTextureData::from_pixels(TextureFormat::RGBA32, *w, *h, rgba) {
            mine.insert(name.clone(), ctx.register_texture(data));
        }
    }
}
