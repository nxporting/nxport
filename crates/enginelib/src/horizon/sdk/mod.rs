// The SDK functions the engine replaces, by the mangled names the game's binaries contain, in layers per SDK version.
// A layer holds what its version adds or changes; a game whose SDK is version V looks a name up in the newest layer not
// newer than V, then in each older layer, then in `base` (everything whose first version is unknown: older than every
// version looked at). A version older than every layer starts at the oldest. The engine's implementations are named for
// what they do; a layer maps an SDK version's names and signatures onto them (`adapt!` for a different signature).
//
// Every loader resolves through here: the game's imports, the sdk module's references to its own and outside symbols,
// the sdk module's own definitions (interposed, so calls inside the SDK reach the same implementation) and mods'
// imports.

use std::collections::HashMap;
use std::sync::OnceLock;

pub enum Bind {
    /// An extern "C" function, called through an HLE trampoline (or its adapter: crate::guest::exec::hle_abi).
    Func(crate::guest::exec::hle_abi::Hle),
    /// The address of a data symbol.
    Data(fn() -> usize),
}

/// A binding: a mangled name (a name ending in `*` matches every name with that prefix, after exact names).
pub struct Entry(pub &'static str, pub Bind);

/// What a name resolves to.
#[derive(Clone, Copy, Debug)]
pub enum Target {
    /// Its address, and which function it is (crate::guest::exec::hle_abi::Hle::id).
    Func(usize, &'static str),
    Data(usize),
}

/// `func!(path(_, _))`: function `path` (two parameters), as `crate::hle!` takes it.
macro_rules! func {
    ($($f:ident)::+ ($($a:tt),*)) => {
        $crate::horizon::sdk::Bind::Func($crate::guest::exec::hle_abi::Hle::of_const(
            $($f)::+ as unsafe extern "C" fn($($a),*) -> _,
            $($f)::+ as *const (),
            stringify!($($f)::+),
        ))
    };
}

/// An extern "C" adapter defined in place: an SDK version's signature onto the engine's implementation.
#[allow(unused_macros)]
macro_rules! adapt {
    (fn($($a:ident: $t:ty),*) $(-> $r:ty)? $b:block) => {{
        unsafe extern "C" fn adapter($($a: $t),*) $(-> $r)? $b
        $crate::horizon::sdk::Bind::Func($crate::guest::exec::hle_abi::Hle::of_const(
            adapter as unsafe extern "C" fn($($t),*) $(-> $r)?,
            adapter as *const (),
            concat!(file!(), ":", line!(), ":", column!()),
        ))
    }};
}

// The host C library's errno and stdout, which the game's `__errno_location` and `stdout` imports name (its printf /
// fflush are the host's too).
extern "C" {
    fn clock() -> libc::clock_t;
    #[cfg_attr(target_vendor = "apple", link_name = "__error")]
    #[cfg_attr(windows, link_name = "_errno")]
    fn errno_location() -> *mut libc::c_int;
    #[cfg(target_vendor = "apple")]
    static mut __stdoutp: *mut libc::FILE;
    #[cfg(windows)]
    fn __acrt_iob_func(index: u32) -> *mut libc::FILE;
}

/// The address of a variable holding the host's stdout.
fn stdout_variable() -> usize {
    #[cfg(target_vendor = "apple")]
    {
        std::ptr::addr_of_mut!(__stdoutp) as usize
    }
    // The CRT has no stdout variable, only a function: keep its result in one of ours.
    #[cfg(windows)]
    {
        static STDOUT: OnceLock<usize> = OnceLock::new();
        STDOUT.get_or_init(|| unsafe { __acrt_iob_func(1) } as usize) as *const usize as usize
    }
}

mod base;
mod releases;
mod v0_12;
mod v1_6;
mod v3_5;
mod v13_3;
mod v15_3;
mod v20_5;
mod v4_4;
mod v5_5;
mod v7_3;
mod v8_2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SdkVersion(pub u32, pub u32, pub u32);

impl std::fmt::Display for SdkVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

pub struct Layer {
    pub name: &'static str,
    /// The first SDK version this layer describes.
    pub from: SdkVersion,
    pub tables: &'static [&'static [Entry]],
    /// NVN functions handed out by nvnDeviceGetProcAddress (kept apart from the linked names: the sdk module holds the
    /// NVN driver, whose own definitions must not be interposed).
    pub nvn_procs: &'static [&'static [Entry]],
    /// NVN_API_MAJOR / MINOR_VERSION of this SDK's NVN headers (games require that major and at least that minor).
    pub nvn_api: Option<(i32, i32)>,
    /// Bytes by which the thread object's fields after its fiber pointers (TLS values, name, lock, handle) lie further
    /// than in the newest layout, and the object is longer.
    pub thread_tail_shift: Option<usize>,
    /// Whether nn::audio::AudioRendererHandle is two words, the service object and the client state block its inline
    /// functions read (rendering time limit, voice drop), rather than the service object alone.
    pub audio_handle_state: Option<bool>,
    /// Command memory each NVN command takes in this release's driver (GetCommandMemoryUsed), by function name. Read
    /// only from the game's own layer: an older driver's sizes say nothing about a newer one.
    pub command_costs: Option<&'static [(&'static str, usize)]>,
    /// nvnDeviceGetInteger answers this release's driver gives that differ from the engine's defaults (NVNdeviceInfo,
    /// value). Read only from the game's own layer, as command_costs.
    pub device_integers: Option<&'static [(i32, i32)]>,
}

/// Version layers, oldest first.
static LAYERS: &[&Layer] = &[&v0_12::LAYER, &v1_6::LAYER, &v3_5::LAYER, &v4_4::LAYER, &v5_5::LAYER, &v7_3::LAYER, &v8_2::LAYER, &v13_3::LAYER, &v15_3::LAYER, &v20_5::LAYER];

static BASE: &Layer = &base::LAYER;

static VERSION: OnceLock<Option<SdkVersion>> = OnceLock::new();

/// Records the game's SDK version (the sdk module's nnSdk middleware string); before any lookup.
pub fn set_version(v: Option<SdkVersion>) {
    let _ = VERSION.set(v);
}

pub fn version() -> Option<SdkVersion> {
    VERSION.get().copied().flatten()
}

struct Chain {
    layers: Vec<&'static Layer>,
    /// Per layer: exact names, then prefixes.
    maps: Vec<HashMap<&'static str, &'static Bind>>,
    prefixes: Vec<Vec<(&'static str, &'static Bind)>>,
}

fn chain() -> &'static Chain {
    static C: OnceLock<Chain> = OnceLock::new();
    C.get_or_init(|| {
        let v = version();
        let start = match v {
            Some(v) => LAYERS.iter().rposition(|l| l.from <= v).unwrap_or(0),
            None => LAYERS.len() - 1,
        };
        let mut layers: Vec<&'static Layer> = LAYERS[..=start].iter().rev().copied().collect();
        layers.push(BASE);
        let names: Vec<&str> = layers.iter().map(|l| l.name).collect();
        match v {
            Some(v) if LAYERS[start].from.0 == v.0 && LAYERS[start].from.1 == v.1 => {
                println!("[+] SDK {v}: {}", names.join(" > "))
            }
            Some(v) if releases::RELEASES.contains(&v) => println!(
                "[!] SDK {v}: a known release without a layer of its own (nothing recorded for it yet); the closest: {} (a \
                 function this release changed may behave as in an older one)",
                names.join(" > ")
            ),
            Some(v) => println!(
                "[!] SDK {v}: not a known release, no layer for it; the closest: {} (a function this version changed may \
                 behave as in an older one)",
                names.join(" > ")
            ),
            None => println!("[!] SDK version unknown: {}", names.join(" > ")),
        }
        let entries = |l: &&'static Layer| l.tables.iter().flat_map(|t| t.iter());
        let maps = layers
            .iter()
            .map(|l| entries(l).filter(|e| !e.0.ends_with('*')).map(|e| (e.0, &e.1)).collect())
            .collect();
        let prefixes = layers
            .iter()
            .map(|l| entries(l).filter_map(|e| Some((e.0.strip_suffix('*')?, &e.1))).collect())
            .collect();
        Chain { layers, maps, prefixes }
    })
}

fn target(b: &Bind) -> Target {
    match b {
        Bind::Func(h) => Target::Func(crate::guest::exec::hle_abi::record(*h) as usize, h.id()),
        Bind::Data(d) => Target::Data(d()),
    }
}

/// What `name` resolves to for this game's SDK version.
pub fn lookup(name: &str) -> Option<Target> {
    let c = chain();
    for (map, prefixes) in c.maps.iter().zip(&c.prefixes) {
        if let Some(b) = map.get(name) {
            return Some(target(b));
        }
        if let Some((_, b)) = prefixes.iter().find(|(p, _)| name.starts_with(p)) {
            return Some(target(b));
        }
    }
    // Libraries kept as tables of their own (the movie library ships in its own module).
    crate::horizon::movie::lookup(name)
        .or_else(|| crate::horizon::audio::out::lookup(name))
        .map(|f| Target::Func(f, Box::leak(name.to_string().into_boxed_str())))
}

/// The NVN function nvnDeviceGetProcAddress hands out for `name` (newest layer first), as a host function address.
pub fn nvn_proc(name: &str) -> Option<usize> {
    chain().layers.iter().flat_map(|l| l.nvn_procs.iter().flat_map(|t| t.iter())).find(|e| e.0 == name).map(|e| match target(&e.1) {
        Target::Func(a, _) => a,
        Target::Data(a) => a,
    })
}

/// Every name the layers bind.
pub fn names() -> impl Iterator<Item = &'static str> {
    let mut v: Vec<&'static str> = chain().maps.iter().flat_map(|m| m.keys().copied()).collect();
    v.sort_unstable();
    v.dedup();
    v.into_iter()
}

/// thread_tail_shift of this game's SDK (the newest layer that knows it; 0 for an unknown version).
/// audio_handle_state of this game's SDK (the newest layer that knows it; one word for an unknown version).
pub fn audio_handle_state() -> bool {
    static S: OnceLock<bool> = OnceLock::new();
    *S.get_or_init(|| chain().layers.iter().find_map(|l| l.audio_handle_state).unwrap_or(false))
}

pub fn thread_tail_shift() -> usize {
    static S: OnceLock<usize> = OnceLock::new();
    *S.get_or_init(|| chain().layers.iter().find_map(|l| l.thread_tail_shift).unwrap_or(0))
}

/// The command memory `name` takes in the game's NVN driver, when its release's sizes are known.
pub fn nvn_command_cost(name: &str) -> Option<usize> {
    chain().layers.first()?.command_costs?.iter().find(|(n, _)| *n == name).map(|&(_, b)| b)
}

/// What the game's NVN driver answers for device info `pname`, when its release's answer is known to differ.
pub fn nvn_device_integer(pname: i32) -> Option<i32> {
    chain().layers.first()?.device_integers?.iter().find(|(p, _)| *p == pname).map(|&(_, v)| v)
}

/// The newest of the `known` NVN API versions with `older`'s major (`older` itself if none is newer): what a game built
/// between two layers accepts, as it requires its headers' major and at least their minor.
fn nvn_api_estimate(known: impl Iterator<Item = (i32, i32)>, older: (i32, i32)) -> (i32, i32) {
    known.filter(|a| a.0 == older.0).fold(older, |best, a| if a.1 > best.1 { a } else { best })
}

#[cfg(test)]
mod nvn_api_tests {
    use super::nvn_api_estimate;

    #[test]
    fn estimate_takes_the_newest_minor_of_the_same_major() {
        let known = [(52, 32), (53, 5), (53, 312), (55, 12), (55, 15)];
        // Between 13.3 (55.12) and 15.3 (55.15): 55.15.
        assert_eq!(nvn_api_estimate(known.into_iter(), (55, 12)), (55, 15));
        // After 8.2 (53.312), whose major ends there: unchanged.
        assert_eq!(nvn_api_estimate(known.into_iter(), (53, 312)), (53, 312));
        // Past every known value: the newest.
        assert_eq!(nvn_api_estimate(known.into_iter(), (55, 15)), (55, 15));
    }
}

/// The NVN API version this game's SDK reports: its own layer's. A release without a layer of its own gets the
/// nearest older layer's (strict, guest.sdk_strict), or an estimate the game accepts: games require the major version
/// of their headers and at least their minor, so the newest version known with the older layer's major (a newer
/// layer's minor where the major stayed). Estimated from layers, never from one game.
pub fn nvn_api_version() -> (i32, i32) {
    static V: OnceLock<(i32, i32)> = OnceLock::new();
    *V.get_or_init(|| {
        let older = chain().layers.iter().find_map(|l| l.nvn_api).unwrap_or((55, 15));
        let own = match (version(), chain().layers.first()) {
            (Some(v), Some(l)) => l.from.0 == v.0 && l.from.1 == v.1 && l.nvn_api.is_some(),
            _ => true,
        };
        if own || crate::settings::get().guest.sdk_strict {
            return older;
        }
        let estimate = nvn_api_estimate(LAYERS.iter().filter_map(|l| l.nvn_api), older);
        if estimate != older {
            println!(
                "[!] SDK: NVN API {}.{} estimated for this release (its nearest older layer has {}.{}; guest.sdk_strict keeps that)",
                estimate.0, estimate.1, older.0, older.1
            );
        }
        estimate
    })
}
