// Stages for the buffer textures a draw binds. The code of a stage does not say whether a texel fetch reads a buffer
// texture or a one-dimensional one, nor the type of its texels: the descriptor bound at the handle does. A draw that
// binds one runs a copy of its stage translated for it (Host::buffer_textures), compiled once.

use super::*;
use crate::nvn::layout::TexelClass;
use sass2spv::accessor::{BufferElement, BufferTexture};
use std::sync::{Mutex, OnceLock};

type Variants = Mutex<HashMap<(String, Vec<BufferTexture>), Option<&'static CachedStage>>>;

fn variants() -> &'static Variants {
    static V: OnceLock<Variants> = OnceLock::new();
    V.get_or_init(Default::default)
}

/// Whether any buffer texture exists (draws look for the stages' variants only then).
pub(super) fn active() -> bool {
    super::super::textures::BUFFER_TEXTURES_MADE.load(std::sync::atomic::Ordering::Relaxed) > 0
}

/// The label of a buffer texture (Gfx::buffer_texture) as the element and texel layout it reads as.
pub(in crate::gpu::metal) fn label_of(class: TexelClass, triple: bool) -> String {
    let c = match class {
        TexelClass::Float => 'f',
        TexelClass::Uint => 'u',
        TexelClass::Sint => 's',
    };
    format!("nx-buf:{c}:{}", triple as u8)
}

fn parse(label: &str) -> Option<(BufferElement, bool)> {
    let mut it = label.strip_prefix("nx-buf:")?.split(':');
    let element = match it.next()? {
        "f" => BufferElement::Float,
        "u" => BufferElement::Uint,
        _ => BufferElement::Sint,
    };
    Some((element, it.next()? == "1"))
}

/// `stage` (of NVN stage `nvn_stage`, its code at `code`: data, control) as the draw needs it for the buffer textures in
/// `resolved`: None when it already declares them as bound (or none is bound).
pub(super) unsafe fn variant(
    stage: &'static CachedStage,
    nvn_stage: i32,
    code: (u64, u64),
    resolved: &ResolvedTex,
) -> Option<&'static CachedStage> {
    use objc2_metal::MTLResource;
    let mut want: Vec<BufferTexture> = Vec::new();
    let mut declared_ok = true;
    for tb in &stage.textures {
        let Some(Some(t)) = resolved.iter().find(|r| r.0 == nvn_stage && r.1 == tb.binding).map(|r| &r.2) else { continue };
        if t.textureType() != MTLTextureType::TypeTextureBuffer {
            continue;
        }
        let Some((element, triple)) = t.label().and_then(|l| parse(&l.to_string())) else { continue };
        let bt = BufferTexture { handle: tb.handle_index as i32, cbuf_slot: tb.cbuf_slot, element, triple };
        // A stage from the cache declares its buffer bindings as float texels one to a texel.
        if tb.declared != MTLTextureType::TypeTextureBuffer.0 as usize || element != BufferElement::Float || triple {
            declared_ok = false;
        }
        want.push(bt);
    }
    if want.is_empty() || declared_ok {
        return None;
    }
    want.sort_by_key(|b| (b.handle, b.cbuf_slot));
    want.dedup();
    let mut v = variants().lock().unwrap();
    let key = (stage.entry.clone(), want);
    if let Some(r) = v.get(&key) {
        return *r;
    }
    let index = if nvn_stage == super::STAGE_FRAGMENT { 1 } else { 2 };
    let made = super::super::shader_cache::translate_buffer_variant(code.0, code.1, index, &key.1);
    if made.is_none() {
        println!("[!] Gfx: {} could not be translated for its buffer textures", stage.entry);
    }
    v.insert(key, made);
    made
}
