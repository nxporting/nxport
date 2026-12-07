// Unity games (IL2CPP): Unity's own quality settings, changed while the game runs as a game's options menu would change
// them, through the engine functions Unity registers for its scripts ("internal calls", looked up by name).
//
// The lookup is IL2CPP's own il2cpp_codegen_resolve_icall, found in main's code, not at a per-version address: the
// generated code calls it with x0 = "UnityEngine.<Class>::<method>(<signature>)" (adrp x0; add x0; bl) at every
// internal call, and it returns the function (it raises for a name the game did not register, so only registered names
// are asked: registered). Its insides differ by release (2017 builds a std::string first), so only its contract is
// used. Calls run on the game's main thread (profile::main_thread_tick) once a frame was presented: Unity registers
// its internal calls and loads its QualitySettings (from globalgamemanagers) before it starts its graphics, and calls
// made earlier crash on an empty table or a null QualitySettings. They go through guest::call, so they reach the game's
// code natively on Apple silicon and through its lifted code elsewhere.
//
// Which names to ask for follows the game's Unity version, read from its data (version), in a table with an entry per
// release where a name changed (APIS), as horizon::sdk has a layer per SDK release: never a name tried to see if it
// exists. A version with no entry greys the menu with the reason.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// The lookup's address, if main is a Unity IL2CPP game (found once).
fn resolver() -> Option<usize> {
    static R: OnceLock<Option<usize>> = OnceLock::new();
    *R.get_or_init(|| unsafe { find_resolver() })
}

/// Whether the running game is Unity (IL2CPP).
pub fn detected() -> bool {
    resolver().is_some()
}

/// The game's Unity version (major, minor, patch), from the header of its RomFS's Data/globalgamemanagers: a Unity
/// SerializedFile, big-endian, whose metadata starts with the NUL-terminated version string ("2017.4.9f1"). The header
/// is 20 bytes (metadata size, file size, format, data offset, endianness + 3 reserved); from format 22 on, 48 (then
/// u32 metadata size, u64 file size, u64 data offset, u64 reserved).
pub fn version() -> Option<(u32, u32, u32)> {
    static V: OnceLock<Option<(u32, u32, u32)>> = OnceLock::new();
    *V.get_or_init(|| {
        let file = std::fs::read(crate::game::romfs().join("Data/globalgamemanagers")).ok()?;
        let (s, v) = parse_version(&file)?;
        println!("[+] Unity {s}");
        Some(v)
    })
}

/// A SerializedFile's version string and its (major, minor, patch) (see `version`).
fn parse_version(file: &[u8]) -> Option<(&str, (u32, u32, u32))> {
    let format = u32::from_be_bytes(file.get(8..12)?.try_into().ok()?);
    let s = file.get(if format >= 22 { 48 } else { 20 }..)?;
    let s = std::str::from_utf8(&s[..s.iter().position(|&c| c == 0)?]).ok()?;
    // "2017.4.9f1": the release letter and its number follow the patch.
    let mut n = s.split(|c: char| !c.is_ascii_digit()).map(|p| p.parse::<u32>());
    Some((s, (n.next()?.ok()?, n.next()?.ok()?, n.next()?.ok()?)))
}

/// The names of the internal calls the menu's settings use, as one Unity release has them ((set, get) each). The
/// generated code passes them with their signature; Unity's lookup also takes a name registered without one, as
/// releases before 2018 register theirs.
struct Api {
    /// The first release these names hold for.
    since: (u32, u32),
    /// Texture size: mips of each texture's top not uploaded (0 full size .. 3 an eighth of each side).
    texture_limit: (&'static str, &'static str),
    /// Vblanks per frame (1: 60 fps, 2: 30 fps).
    vsync_count: (&'static str, &'static str),
    /// Distance factor for LOD switching (float).
    lod_bias: (&'static str, &'static str),
}

/// Newest first; a game takes the newest at or below its version. Sources: Unity's Scripting API reference for each
/// release (docs.unity3d.com/<release>/Documentation/ScriptReference/QualitySettings-<property>.html).
const APIS: [Api; 2] = [
    // 2022.2: masterTextureLimit became globalTextureMipmapLimit (its page first exists in the 2022.2 reference; the
    // old property stays, obsolete).
    Api {
        since: (2022, 2),
        texture_limit: (
            "UnityEngine.QualitySettings::set_globalTextureMipmapLimit(System.Int32)",
            "UnityEngine.QualitySettings::get_globalTextureMipmapLimit()",
        ),
        vsync_count: ("UnityEngine.QualitySettings::set_vSyncCount(System.Int32)", "UnityEngine.QualitySettings::get_vSyncCount()"),
        lod_bias: ("UnityEngine.QualitySettings::set_lodBias(System.Single)", "UnityEngine.QualitySettings::get_lodBias()"),
    },
    // 5.6: the first release with Switch support.
    Api {
        since: (5, 6),
        texture_limit: (
            "UnityEngine.QualitySettings::set_masterTextureLimit(System.Int32)",
            "UnityEngine.QualitySettings::get_masterTextureLimit()",
        ),
        vsync_count: ("UnityEngine.QualitySettings::set_vSyncCount(System.Int32)", "UnityEngine.QualitySettings::get_vSyncCount()"),
        lod_bias: ("UnityEngine.QualitySettings::set_lodBias(System.Single)", "UnityEngine.QualitySettings::get_lodBias()"),
    },
];

/// The running game's names, if its version is known and has them.
fn api() -> Option<&'static Api> {
    let (major, minor, _) = version()?;
    APIS.iter().find(|a| (major, minor) >= a.since)
}

/// Why the Unity settings cannot apply to this game, if they cannot (the menu shows it).
pub fn unavailable() -> Option<String> {
    // Lifted hosts: a call into the game's code from inside an HLE wait (main_thread_tick) crashes in the game's lifted
    // code (Cuphead, 2026-12-06: even setting the texture limit to its own value; the resolver itself is right). Nested
    // guest calls from HLE code are not safe there yet.
    if !cfg!(nx_native) {
        return Some("not yet on this platform".into());
    }
    match version() {
        None => Some("its Unity version is unknown".into()),
        Some(v) if api().is_none() => Some(format!("Unity {}.{} predates Switch support", v.0, v.1)),
        Some(_) => None,
    }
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

/// Whether the game's Unity registered internal call `name`: its registration string is in the image, with the
/// signature (newer releases) or without it (2017: "UnityEngine.QualitySettings::set_masterTextureLimit"). The wrapper
/// raises an exception for a name it does not have, so it is only asked for names registered here.
fn registered(name: &str) -> bool {
    let base = crate::guest::loader::main_base();
    let (start, end) = (base + crate::guest::loader::main_text_size(), crate::guest::loader::guest_end());
    if base == 0 || end <= start {
        return false;
    }
    let image = unsafe { std::slice::from_raw_parts(start as *const u8, end - start) };
    let bare = name.split('(').next().unwrap_or(name);
    [name, bare].iter().any(|n| {
        let mut want = n.as_bytes().to_vec();
        want.push(0);
        image.windows(want.len()).any(|w| w == want.as_slice())
    })
}

/// Unity's frame interval in seconds (a float in main's data), if found. Its NVN device waits each frame, one vsync
/// event at a time, until 0.9 x the interval has passed since the previous frame; the setter makes the interval
/// max(1, vSyncCount) / 60 with 60 written in its code (mov w9, #0x42700000; fmov s1, w9; str w1, [x8]; adrp x8;
/// add x8, x8, #lo; fdiv s0, s0, s1; str s0, [x8]), whatever Application.targetFrameRate says.
fn frame_interval() -> Option<usize> {
    static F: OnceLock<Option<usize>> = OnceLock::new();
    *F.get_or_init(|| unsafe {
        let base = crate::guest::loader::main_base();
        let len = crate::guest::loader::main_text_size();
        if base == 0 || len < 32 {
            return None;
        }
        let text = std::slice::from_raw_parts(base as *const u32, len / 4);
        let sx = |v: u32, bits: u32| ((v << (32 - bits)) as i32 >> (32 - bits)) as i64;
        let mut found = None;
        for i in 0..text.len().saturating_sub(7) {
            let w = &text[i..i + 7];
            if w[0] != 0x52a8_4e09 || w[1] != 0x1e27_0121 || w[2] != 0xb900_0101 || w[3] & 0x9f00_001f != 0x9000_0008 {
                continue;
            }
            if w[4] & 0xffc0_03ff != 0x9100_0108 || w[5] != 0x1e21_1800 || w[6] != 0xbd00_0100 {
                continue;
            }
            if found.is_some() {
                println!("[!] Unity: two frame-interval setters; the frame rate stays the game's above 60");
                return None;
            }
            let pc = base + (i + 3) * 4;
            let page = (pc & !0xfff) as i64 + (sx(((w[3] >> 5) & 0x7ffff) << 2 | (w[3] >> 29) & 3, 21) << 12);
            found = Some((page + ((w[4] >> 10) & 0xfff) as i64) as usize);
        }
        match found {
            Some(a) => println!("[+] Unity: frame interval at main+{:#x} ({} s)", a - base, *(a as *const f32)),
            None => println!("[!] Unity: no frame-interval setter found; the frame rate stays at most 60"),
        }
        found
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
fn lookup(name: &str) -> Option<usize> {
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

/// One of Unity's int settings: what was last set and the game's own value (i32::MIN: not set / not read yet).
struct IntSetting {
    /// Its (set, get) in a release's names.
    names: fn(&Api) -> (&'static str, &'static str),
    applied: AtomicI32,
    game: AtomicI32,
}
impl IntSetting {
    const fn new(names: fn(&Api) -> (&'static str, &'static str)) -> Self {
        IntSetting { names, applied: AtomicI32::new(i32::MIN), game: AtomicI32::new(i32::MIN) }
    }

    /// Sets `want` (None: the game's own) when it changed. The game's own value is read before the first change, to go
    /// back to.
    fn apply(&self, want: Option<i32>) {
        // i32::MIN: never set; i32::MIN + 1: the game's own.
        let (want, own) = match want {
            Some(v) => (v, false),
            None => (i32::MIN + 1, true),
        };
        let last = self.applied.load(Relaxed);
        if want == last || (own && last == i32::MIN) {
            return;
        }
        let Some(api) = api() else { return };
        let (set_name, get_name) = (self.names)(api);
        let (Some(set), Some(get)) = (lookup(set_name), lookup(get_name)) else { return };
        if self.game.load(Relaxed) == i32::MIN {
            self.game.store(unsafe { crate::guest::call(get, &[]) } as i32, Relaxed);
        }
        self.applied.store(want, Relaxed);
        let value = if own { self.game.load(Relaxed) } else { want };
        unsafe { crate::guest::call(set, &[value as u32 as u64]) };
        let what = set_name.split("::set_").nth(1).and_then(|s| s.split('(').next()).unwrap_or(set_name);
        println!("[+] Unity: {what} = {value}{}", if own { " (the game's own)" } else { "" });
    }
}

/// Texture size (Api::texture_limit).
static TEXTURE: IntSetting = IntSetting::new(|a| a.texture_limit);
/// Frame rate: vSyncCount (Api::vsync_count); above 60 the frame interval itself (frame_interval).
static VSYNC_COUNT: IntSetting = IntSetting::new(|a| a.vsync_count);
/// The frame interval last written above 60 fps (f32 bits; u32::MAX: the game's).
static INTERVAL_SET: AtomicU32 = AtomicU32::new(u32::MAX);
/// LOD bias: what was last set (percent of the game's own; i32::MIN none) and the game's own (f32 bits; 0: not read).
static LOD_BIAS: AtomicI32 = AtomicI32::new(i32::MIN);
static GAME_LOD_BIAS: AtomicU32 = AtomicU32::new(0);

/// Whether the game runs above the console's 60 fps by its Frame Rate setting: Unity steps its time by the real time
/// a frame took (Time.deltaTime), so its presents need not keep the console's interval.
pub fn real_time() -> bool {
    let f = crate::host::live::unity().frame_rate;
    detected() && f > 60 && frame_interval().is_some()
}

/// Applies the Unity settings that changed (main thread, from profile::main_thread_tick).
pub fn tick() {
    // Game code runs through guest::call; only natively (Apple silicon) for now: see unavailable().
    if unavailable().is_some() || resolver().is_none() || api().is_none() || crate::gpu::try_backend().map_or(0, |b| b.presented_frames()) == 0 {
        return;
    }
    let s = crate::host::live::unity();
    TEXTURE.apply((s.texture_size >= 0).then_some(s.texture_size));
    let above = s.frame_rate > 60 && frame_interval().is_some();
    VSYNC_COUNT.apply(match s.frame_rate {
        30 => Some(2),
        60 => Some(1),
        _ if above => Some(1),
        _ => None,
    });
    // Above 60: the interval for the rate (0 unlimited), written every frame (Unity's setter writes it again when
    // vSyncCount changes); the emulated display refreshes at that rate, since the device waits for a new vsync event
    // each frame. Back at or below 60, the setter's own value for the current vSyncCount.
    if let Some(at) = frame_interval() {
        let p = at as *mut f32;
        if above {
            let v = if s.frame_rate == crate::settings::UNITY_UNLIMITED { 0.0 } else { 1.0 / s.frame_rate as f32 };
            unsafe { p.write_volatile(v) };
            if INTERVAL_SET.swap(v.to_bits(), Relaxed) != v.to_bits() {
                println!("[+] Unity: frame interval = {v} s");
            }
        } else if INTERVAL_SET.swap(u32::MAX, Relaxed) != u32::MAX {
            let get = api().and_then(|a| lookup(a.vsync_count.1));
            let n = get.map_or(1, |g| unsafe { crate::guest::call(g, &[]) } as i32).max(1);
            unsafe { p.write_volatile(n as f32 / 60.0) };
            println!("[+] Unity: frame interval = {} s (the game's)", n as f32 / 60.0);
        }
    }
    crate::horizon::vi::set_vsync_rate(match s.frame_rate {
        crate::settings::UNITY_UNLIMITED if above => 1000,
        f if above => f,
        _ => 60,
    });
    let percent = s.lod_bias_percent as i32;
    let last = LOD_BIAS.load(Relaxed);
    if percent == last || (percent == 100 && last == i32::MIN) {
        return;
    }
    if GAME_LOD_BIAS.load(Relaxed) == 0 {
        let Some(get) = api().and_then(|a| lookup(a.lod_bias.1)) else { return };
        GAME_LOD_BIAS.store(unsafe { crate::guest::call_f32(get, None) }.to_bits(), Relaxed);
    }
    LOD_BIAS.store(percent, Relaxed);
    let Some(set) = api().and_then(|a| lookup(a.lod_bias.0)) else { return };
    let v = f32::from_bits(GAME_LOD_BIAS.load(Relaxed)) * percent as f32 / 100.0;
    unsafe { crate::guest::call_f32(set, Some(v)) };
    println!("[+] Unity: lodBias = {v} ({percent}% of the game's)");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(format: u32, version: &str) -> Vec<u8> {
        let mut f = vec![0u8; if format >= 22 { 48 } else { 20 }];
        f[8..12].copy_from_slice(&format.to_be_bytes());
        f.extend_from_slice(version.as_bytes());
        f.push(0);
        f
    }

    /// Both header layouts, as Cuphead (format 17, 2017.4.9f1) and Among Us (format 22, 2022.3.44f1) have them.
    #[test]
    fn version_from_both_header_layouts() {
        assert_eq!(parse_version(&header(17, "2017.4.9f1")), Some(("2017.4.9f1", (2017, 4, 9))));
        assert_eq!(parse_version(&header(22, "2022.3.44f1")), Some(("2022.3.44f1", (2022, 3, 44))));
        assert_eq!(parse_version(&[0; 8]), None);
    }

    /// The newest entry at or below a version, and none before Switch support.
    #[test]
    fn api_entry_by_version() {
        let pick = |v: (u32, u32)| APIS.iter().find(|a| v >= a.since).map(|a| a.texture_limit.0);
        assert!(pick((2017, 4)).unwrap().contains("set_masterTextureLimit"));
        assert!(pick((2022, 1)).unwrap().contains("set_masterTextureLimit"));
        assert!(pick((2022, 2)).unwrap().contains("set_globalTextureMipmapLimit"));
        assert!(pick((6000, 0)).unwrap().contains("set_globalTextureMipmapLimit"));
        assert_eq!(pick((5, 5)), None);
        assert!(APIS.windows(2).all(|w| w[0].since > w[1].since), "APIS must be newest first");
    }
}
