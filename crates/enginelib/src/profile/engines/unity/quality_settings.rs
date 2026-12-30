// UnityEngine.QualitySettings, as the player set them in the Game menu.
//
// Calls run on the game's main thread (profile::main_thread_tick) once a frame was presented: Unity registers its
// internal calls and loads its QualitySettings (from globalgamemanagers) before it starts its graphics, and calls made
// earlier crash on an empty table or a null QualitySettings. They go through guest::call, so they reach the game's code
// natively on Apple silicon and through its lifted code elsewhere.
//
// Which names to ask for follows the game's Unity version, read from its data (version), in a table with an entry per
// release where a name changed (APIS), as horizon::sdk has a layer per SDK release: never a name tried to see if it
// exists. A version with no entry greys the menu with the reason.

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;

use super::internal_calls::{lookup, resolver};
use super::{detected, version};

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
    match version() {
        None => Some("its Unity version is unknown".into()),
        Some(v) if api().is_none() => Some(format!("Unity {}.{} predates Switch support", v.0, v.1)),
        Some(_) => None,
    }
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
    // Game code runs through guest::call: natively on Apple silicon, through its lifted code elsewhere.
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
