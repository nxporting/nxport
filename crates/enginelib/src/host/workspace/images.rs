// Pictures the tools show in their windows: a tool queues RGBA pixels under a key from any thread, the overlay registers
// them with its Dear ImGui context before a frame, and the tool draws them by key.

use std::collections::HashMap;
use std::sync::Mutex;

use dear_imgui_rs::texture::{ManagedTextureId, OwnedTextureData, TextureFormat};
use dear_imgui_rs::Context;

struct Images {
    queued: Vec<(String, u32, u32, Vec<u8>)>,
    registered: Option<HashMap<String, ManagedTextureId>>,
}

static IMAGES: Mutex<Images> = Mutex::new(Images { queued: Vec::new(), registered: None });

/// Queues a picture of `width` x `height` RGBA pixels for `key`.
pub fn queue(key: String, width: u32, height: u32, rgba: Vec<u8>) {
    IMAGES.lock().unwrap().queued.push((key, width, height, rgba));
}

/// The picture registered under `key`, once the overlay has taken it.
pub fn get(key: &str) -> Option<ManagedTextureId> {
    IMAGES.lock().unwrap().registered.as_ref()?.get(key).copied()
}

/// Registers what was queued with the overlay's context (before its frame begins).
pub fn register(ctx: &mut Context) {
    let queued = std::mem::take(&mut IMAGES.lock().unwrap().queued);
    for (key, w, h, rgba) in queued {
        if let Ok(data) = OwnedTextureData::from_pixels(TextureFormat::RGBA32, w, h, &rgba) {
            let id = ctx.register_texture(data);
            IMAGES.lock().unwrap().registered.get_or_insert_with(HashMap::new).insert(key, id);
        }
    }
}
