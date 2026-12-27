// The alpha test (nvnColorStateSetAlphaTest, nvnCommandBufferSetAlphaRef) for fragment stages of the shader cache.
//
// Metal has no alpha test and few draws use one, so the cache's stages do not carry it: such a draw runs a copy of its stage
// translated with the test (msl_specialize, function constants 44 and 45), compiled once.

use super::shader_cache::CachedStage;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

type Variants = Mutex<HashMap<String, Option<&'static CachedStage>>>;

fn variants() -> &'static Variants {
    static V: OnceLock<Variants> = OnceLock::new();
    V.get_or_init(Default::default)
}

/// The stage `fs` with the alpha test, compiled on this thread the first time; None (the draw is made without the test,
/// logged) when the stage cannot be translated again to what the cache holds.
pub(super) unsafe fn variant(fs: &'static CachedStage, code: (u64, u64)) -> Option<&'static CachedStage> {
    let mut v = variants().lock().unwrap();
    if let Some(r) = v.get(&fs.entry) {
        return *r;
    }
    let made = (|| {
        let t = super::shader_cache::translate_alpha_tested(code.0, code.1)?;
        if t.entry != fs.entry || !t.specialized.contains("alpha_func [[") {
            return None;
        }
        let entry = format!("{}_at", fs.entry);
        let msl = t.specialized.replacen(&format!(" {}(", fs.entry), &format!(" {entry}("), 1);
        let lib = super::shader_cache::compile_variant(&msl, &entry)?;
        super::translated::register_dynamic_library(&entry, lib);
        let mut st = fs.clone();
        st.entry = entry;
        // The compute, argument-buffer and early-testing versions belong to the original entry.
        st.early = None;
        st.tiny_kernel = false;
        st.tiny_clears = false;
        st.batch_cbufs = None;
        st.args = None;
        Some(&*Box::leak(Box::new(st)))
    })();
    if made.is_none() {
        println!("[!] Gfx: alpha test not applied to {}: its stage could not be translated again", fs.entry);
    }
    v.insert(fs.entry.clone(), made);
    made
}
