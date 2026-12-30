// Unity's internal calls: the engine functions it registers for its scripts, looked up by name.
//
// The lookup is IL2CPP's own il2cpp_codegen_resolve_icall, found in main's code, not at a per-version address: the
// generated code calls it with x0 = "UnityEngine.<Class>::<method>(<signature>)" (adrp x0; add x0; bl) at every
// internal call, and it returns the function (it raises for a name the game did not register, so only registered names
// are asked: registered). Its insides differ by release (2017 builds a std::string first), so only its contract is used.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// The lookup's address, if main is a Unity IL2CPP game (found once).
pub fn resolver() -> Option<usize> {
    static R: OnceLock<Option<usize>> = OnceLock::new();
    *R.get_or_init(|| unsafe { find_resolver() })
}

unsafe fn find_resolver() -> Option<usize> {
    let base = crate::guest::loader::main_base();
    let len = crate::guest::loader::main_text_size();
    if base == 0 || len < 16 {
        return None;
    }
    let text = std::slice::from_raw_parts(base as *const u32, len / 4);
    let sx = |v: u32, bits: u32| ((v << (32 - bits)) as i32 >> (32 - bits)) as i64;
    // (instruction index, name string, target) of each site, in address order.
    let mut sites: Vec<(usize, usize, usize)> = Vec::new();
    for i in 0..text.len().saturating_sub(2) {
        let (w, w2, w3) = (text[i], text[i + 1], text[i + 2]);
        // adrp x0, page; add x0, x0, #lo; bl target
        if w & 0x9f00_001f != 0x9000_0000 || w2 & 0xffc0_03ff != 0x9100_0000 || w3 & 0xfc00_0000 != 0x9400_0000 {
            continue;
        }
        let pc = base + i * 4;
        let page = (pc & !0xfff) as i64 + (sx(((w >> 5) & 0x7ffff) << 2 | (w >> 29) & 3, 21) << 12);
        let s = (page + ((w2 >> 10) & 0xfff) as i64) as usize;
        if !is_icall_name(s, base, len) {
            continue;
        }
        let target = (pc as i64 + 8 + sx(w3 & 0x03ff_ffff, 26) * 4) as usize;
        sites.push((i, s, target));
    }
    // IL2CPP's generated code resolves each internal call with one function. Some releases (2017) test its result and,
    // when null, pass the same name to a second function that raises MissingMethodException:
    //     adrp x0, name; add x0, ..; bl resolver; mov xN, x0; cbnz xN, ..; adrp x0, name; add x0, ..; bl raise
    // A site in that second place is the failure path; the resolver is the one target never in it.
    let mut on_failure: std::collections::HashSet<usize> = std::collections::HashSet::new();
    for w in sites.windows(2) {
        let ((i0, s0, t0), (i1, s1, t1)) = (w[0], w[1]);
        let tested = text[i1 - 2] & 0xffff_ffe0 == 0xaa00_03e0 && text[i1 - 1] & 0x7e00_0000 == 0x3400_0000;
        if i1 == i0 + 5 && s0 == s1 && t0 != t1 && tested {
            on_failure.insert(t1);
        }
    }
    let mut resolvers: HashMap<usize, u32> = HashMap::new();
    for &(_, _, t) in sites.iter().filter(|(_, _, t)| !on_failure.contains(t)) {
        *resolvers.entry(t).or_default() += 1;
    }
    if resolvers.len() != 1 {
        if !sites.is_empty() {
            println!("[!] Unity: internal-call names go to {} different functions; not IL2CPP's pattern", resolvers.len());
        }
        return None;
    }
    let (&resolver, &n) = resolvers.iter().next()?;
    println!("[+] Unity: internal-call resolver at main+{:#x} ({n} call sites)", resolver - base);
    Some(resolver)
}

/// Whether the game's Unity registered internal call `name`: its registration string is in main's read-only data, with
/// the signature (newer releases) or without it (2017: "UnityEngine.QualitySettings::set_masterTextureLimit"). The
/// wrapper raises an exception for a name it does not have, so it is only asked for names registered here.
fn registered(name: &str) -> bool {
    let base = crate::guest::loader::main_base();
    let (offset, len) = crate::guest::loader::main_rodata();
    if base == 0 || len == 0 {
        return false;
    }
    // SAFETY: main's read-only data, mapped while the game runs.
    let image = unsafe { std::slice::from_raw_parts((base + offset) as *const u8, len) };
    let bare = name.split('(').next().unwrap_or(name);
    [name, bare].iter().any(|n| {
        let mut want = n.as_bytes().to_vec();
        want.push(0);
        image.windows(want.len()).any(|w| w == want.as_slice())
    })
}

/// Whether `s` (outside main's code, in the image) holds "UnityEngine.<...>::<...>(...)".
unsafe fn is_icall_name(s: usize, base: usize, text_len: usize) -> bool {
    let end = crate::guest::loader::guest_end();
    if s < base + text_len || end == 0 || s + 128 > end {
        return false;
    }
    let b = std::slice::from_raw_parts(s as *const u8, 128);
    let Some(len) = b.iter().position(|&c| c == 0) else { return false };
    let name = &b[..len];
    name.starts_with(b"UnityEngine.") && name.ends_with(b")") && name.windows(2).any(|w| w == b"::")
}

/// Unity's engine function for internal call `name` ("UnityEngine.Class::method(signature)"), or None.
pub fn lookup(name: &str) -> Option<usize> {
    static CACHE: Mutex<Option<HashMap<String, Option<usize>>>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(&f) = cache.get(name) {
        return f;
    }
    let resolve = resolver()?;
    let f = if registered(name) {
        let c = std::ffi::CString::new(name).ok()?;
        Some(unsafe { crate::guest::call(resolve, &[c.as_ptr() as u64]) } as usize).filter(|&f| f != 0)
    } else {
        None
    };
    if f.is_none() {
        println!("[!] Unity: no internal call {name}");
    }
    cache.insert(name.to_string(), f);
    f
}
