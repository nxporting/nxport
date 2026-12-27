// NVN devices: device info, the bootstrap loader, nvnDeviceGetProcAddress, stubs for functions without an
// implementation, and the guest entries handed out.

use super::*;

// Last-resort fallback: only used if the labeled-stub pool below is
// exhausted or a null name slips through. Prefer the labeled pool -- this
// one genuinely can't say which NVN function it's standing in for.
#[no_mangle]
pub unsafe extern "C" fn hle_nvn_generic_stub() -> usize {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvn_generic_stub");
    0
}

// Labelled stubs for unimplemented NVN functions: each unimplemented name the game looks up gets a slot of its own
// from this pool, so every call logs the function's name, a call count, its first two arguments and the guest return
// address.
pub(crate) const NVN_LABELED_STUB_POOL_SIZE: usize = 320;

pub(crate) static NVN_STUB_NAMES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn nvn_stub_index_for_name(name: &str) -> Option<usize> {
    let mut names = NVN_STUB_NAMES.lock().unwrap();
    if let Some(pos) = names.iter().position(|n| n == name) {
        return Some(pos);
    }
    if names.len() >= NVN_LABELED_STUB_POOL_SIZE {
        eprintln!("[!] NVN labeled-stub pool exhausted ({} slots); '{}' falls back to the anonymous stub -- raise NVN_LABELED_STUB_POOL_SIZE", NVN_LABELED_STUB_POOL_SIZE, name);
        return None;
    }
    names.push(name.to_string());
    Some(names.len() - 1)
}

pub(crate) fn nvn_stub_name_for_index(idx: usize) -> String {
    NVN_STUB_NAMES
        .lock()
        .unwrap()
        .get(idx)
        .cloned()
        .unwrap_or_else(|| format!("<unregistered slot {}>", idx))
}

/// A slot's stub was called by guest code at `lr`.
pub(crate) unsafe fn nvn_labeled_stub_called(idx: usize, a0: u64, a1: u64, lr: usize) -> u64 {
    static CALL_COUNTS: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
    let n = {
        let mut counts = CALL_COUNTS.lock().unwrap();
        while counts.len() <= idx {
            counts.push(0);
        }
        counts[idx] += 1;
        counts[idx]
    };
    let name = nvn_stub_name_for_index(idx);
    // Throttled: the same few unimplemented functions can be called hundreds of thousands of times.
    if n <= 3 || n % 5000 == 0 {
        record_hle_call(format!("{} (UNIMPLEMENTED)", name));
        println!(
            "[!] unimplemented NVN function called: '{}' (slot {}, call #{}, arg0=0x{:x}, arg1=0x{:x}, guest_lr=0x{:x})",
            name, idx, n, a0, a1, lr
        );
    }
    0
}

pub(crate) type NvnStubFn = unsafe extern "C" fn(u64, u64) -> u64;

/// One stub per slot: each reports the name registered for its slot (nvn_labeled_stub_called).
macro_rules! labeled_stubs {
    ($($i:literal)+) => {
        pub(crate) static NVN_LABELED_STUB_TABLE: [NvnStubFn; NVN_LABELED_STUB_POOL_SIZE] = [$({
            unsafe extern "C" fn stub(a0: u64, a1: u64) -> u64 {
                let lr = crate::guest_reg!(x30);
                nvn_labeled_stub_called($i, a0, a1, lr)
            }
            stub as NvnStubFn
        }),+];
    };
}

labeled_stubs! {
    0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41
    42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80
    81 82 83 84 85 86 87 88 89 90 91 92 93 94 95 96 97 98 99 100 101 102 103 104 105 106 107 108 109 110 111 112 113 114
    115 116 117 118 119 120 121 122 123 124 125 126 127 128 129 130 131 132 133 134 135 136 137 138 139 140 141 142 143
    144 145 146 147 148 149 150 151 152 153 154 155 156 157 158 159 160 161 162 163 164 165 166 167 168 169 170 171 172
    173 174 175 176 177 178 179 180 181 182 183 184 185 186 187 188 189 190 191 192 193 194 195 196 197 198 199 200 201
    202 203 204 205 206 207 208 209 210 211 212 213 214 215 216 217 218 219 220 221 222 223 224 225 226 227 228 229 230
    231 232 233 234 235 236 237 238 239 240 241 242 243 244 245 246 247 248 249 250 251 252 253 254 255 256 257 258 259
    260 261 262 263 264 265 266 267 268 269 270 271 272 273 274 275 276 277 278 279 280 281 282 283 284 285 286 287 288
    289 290 291 292 293 294 295 296 297 298 299 300 301 302 303 304 305 306 307 308 309 310 311 312 313 314 315 316 317
    318 319
}

pub(crate) fn resolve_unimplemented_nvn(name: &str) -> *const () {
    match nvn_stub_index_for_name(name) {
        Some(idx) => crate::guest::exec::hle_abi::hle(NVN_LABELED_STUB_TABLE[idx]),
        None => crate::hle!(hle_nvn_generic_stub()),
    }
}

/// nvnDeviceGetInteger values of the Tegra X1 driver.
pub(crate) fn known_device_info(pname: i32) -> Option<i32> {
    Some(match pname {
        0 => crate::horizon::sdk::nvn_api_version().0, // NVN_API_MAJOR_VERSION
        1 => crate::horizon::sdk::nvn_api_version().1, // NVN_API_MINOR_VERSION
        2 => 14,      // UNIFORM_BUFFER_BINDINGS_PER_STAGE
        3 => 0x10000, // MAX_UNIFORM_BUFFER_SIZE
        5 => 8,       // COLOR_BUFFER_BINDINGS
        6 => 16,      // VERTEX_BUFFER_BINDINGS
        7 => 4,       // TRANSFORM_FEEDBACK_BUFFER_BINDINGS
        8 => 16,      // SHADER_STORAGE_BUFFER_BINDINGS_PER_STAGE
        9 => 32,      // TEXTURE_BINDINGS_PER_STAGE
        14 => 16,     // VERTEX_ATTRIBUTES
        // Descriptor pools. Maxwell texture (TIC) and sampler (TSC) descriptors are 32 bytes each (as in libnx's deko3d).
        // Reserved entries: 256 each (TotK's own handles start at 258 in both pools). Maximum entries: the handle has
        // 20 bits of texture id and 12 of sampler id (nvnDeviceGetTextureHandle). Kirby and the Forgotten Land sizes its
        // pools from these: maximum entries equal to the reserved ones leave it no texture id to allocate.
        15 | 16 => 32,   // TEXTURE_DESCRIPTOR_SIZE / SAMPLER_DESCRIPTOR_SIZE
        17 | 18 => 256,  // RESERVED_TEXTURE_DESCRIPTORS / RESERVED_SAMPLER_DESCRIPTORS
        36 => 1 << 20,   // MAX_TEXTURE_POOL_SIZE
        37 => 1 << 12,   // MAX_SAMPLER_POOL_SIZE
        27 => 16,        // MAX_TEXTURE_ANISOTROPY
        28 | 31 => 1024, // MAX_COMPUTE_WORK_GROUP_SIZE_X / _THREADS
        29 => 1024,
        30 => 64,
        35 => 8,           // IMAGE_BINDINGS_PER_STAGE
        38 => 16,          // MAX_VIEWPORTS
        40 | 41 | 42 => 1, // SUPPORTS_MIN_MAX_FILTERING / STENCIL8 / ASTC (Tegra X1 has all three)
        43 => 256 * 1024,  // L2_SIZE
        44 => 15,          // MAX_TEXTURE_LEVELS
        45 => 2048,        // MAX_TEXTURE_LAYERS
        // GLSLC GPU-code binary version window (1.16 max; 0.0 min).
        46 => 1,               // MAX_SUPPORTED_GPU_CODE_MAJOR_VERSION
        47 => 0,               // MIN_SUPPORTED_GPU_CODE_MAJOR_VERSION
        48 => 16,              // MAX_SUPPORTED_GPU_CODE_MINOR_VERSION
        49 => 0,               // MIN_SUPPORTED_GPU_CODE_MINOR_VERSION
        61 | 64 | 65 => 16384, // MAX_TEXTURE_SIZE / MAX_CUBE_MAP / MAX_RECTANGLE
        // on NX, virtual pools return zero from unpopulated pages (59), packaged textures may use the sparse tiled
        // form (68) and programmable sample locations exist (76). The other feature flags are second-generation Maxwell
        // features the header lists as unsupported only on older GPUs (passthrough GS 66, viewport swizzle 67, advanced
        // blend 69, draw texture 71, target-independent rasterization 72, coverage to color 73, post-depth coverage 74,
        // images through texture handles 75).
        59 | 66 | 67 | 68 | 69 | 71 | 72 | 73 | 74 | 75 | 76 => 1,
        87 => 1, // SUPPORTS_FRAGMENT_SHADER_INTERLOCK (Maxwell 2 / GM20B has it)
        90 => 0, // SUPPORTS_DEBUG_LAYER: retail consoles have no debug layer
        _ => return None,
    })
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceGetInteger(_device: *const (), pname: i32, v: *mut i32) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnDeviceGetInteger");
    if !v.is_null() {
        *v = device_info(pname);
    }
}

/// What nvnDeviceGetInteger answers for `pname` (the engine's own defaults read it too, so they agree with the game).
pub(crate) fn device_info(pname: i32) -> i32 {
    // Real NVNdeviceInfo values: a wrong one is silent corruption downstream (MEMORY_POOL_PAGE_SIZE in particular feeds
    // the game's own GPU memory-pool size and alignment math).
    const UNIFORM_BUFFER_ALIGNMENT: i32 = 0x4;
    const COUNTER_ALIGNMENT: i32 = 0xA;
    const TRANSFORM_FEEDBACK_BUFFER_ALIGNMENT: i32 = 0xB;
    const TRANSFORM_FEEDBACK_CONTROL_ALIGNMENT: i32 = 0xC;
    const INDIRECT_DRAW_ALIGNMENT: i32 = 0xD;
    const COMMAND_BUFFER_COMMAND_ALIGNMENT: i32 = 0x13;
    const COMMAND_BUFFER_CONTROL_ALIGNMENT: i32 = 0x14;
    const SHADER_SCRATCH_MEMORY_ALIGNMENT: i32 = 0x19;
    const SHADER_SCRATCH_MEMORY_GRANULARITY: i32 = 0x1A;
    const MEMPOOL_TEXTURE_OBJECT_PAGE_ALIGNMENT: i32 = 0x27;
    const INDIRECT_DISPATCH_ALIGNMENT: i32 = 0x35;
    const ZCULL_SAVE_RESTORE_ALIGNMENT: i32 = 0x36;
    const LINEAR_TEXTURE_STRIDE_ALIGNMENT: i32 = 0x38;
    const LINEAR_RENDER_TARGET_STRIDE_ALIGNMENT: i32 = 0x39;
    const MEMORY_POOL_PAGE_SIZE: i32 = 0x3A;
    const UNIFORM_BUFFER_UPDATE_ALIGNMENT: i32 = 0x3C;

    // The game's own driver release first, where its answer is known to differ (horizon::sdk layers).
    if let Some(known) = crate::horizon::sdk::nvn_device_integer(pname) {
        return known;
    }
    // API 55 drivers: the 55.15 driver's own table (the API version itself is the game's).
    let api = crate::horizon::sdk::nvn_api_version();
    if api.0 == 55 {
        return match pname {
            0 => api.0,
            1 => api.1,
            p => match NVN_55_DEVICE_TABLE.get(p as usize) {
                Some(&v) => v as i32,
                None => {
                    println!("[!] nvnDeviceGetInteger: pname {p} is past the driver's table; answering 0");
                    0
                }
            },
        };
    }
    // Older drivers: the X1's values as far as they are known; their tables have not been read.
    match pname {
            MEMORY_POOL_PAGE_SIZE => 0x10000, // 64KB -- Tegra X1 GPU memory pool page size
            MEMPOOL_TEXTURE_OBJECT_PAGE_ALIGNMENT => 0x1000, // 4KB on NX (textures and buffers may not share a 4KB-aligned region)
            UNIFORM_BUFFER_ALIGNMENT | UNIFORM_BUFFER_UPDATE_ALIGNMENT => 0x100,
            COUNTER_ALIGNMENT => 0x10,
            TRANSFORM_FEEDBACK_BUFFER_ALIGNMENT | TRANSFORM_FEEDBACK_CONTROL_ALIGNMENT => 0x100,
            INDIRECT_DRAW_ALIGNMENT | INDIRECT_DISPATCH_ALIGNMENT => 0x4,
            COMMAND_BUFFER_COMMAND_ALIGNMENT | COMMAND_BUFFER_CONTROL_ALIGNMENT => 0x4,
            SHADER_SCRATCH_MEMORY_ALIGNMENT => 0x20,
            SHADER_SCRATCH_MEMORY_GRANULARITY => 0x20000,
            p if known_device_info(p).is_some() => {
                known_device_info(p).unwrap()
            }
            // NVN_DEVICE_INFO_SUPPORTS_CONSERVATIVE_RASTER (second-generation Maxwell or newer; the X1 is one).
            50 => 1,
            ZCULL_SAVE_RESTORE_ALIGNMENT => 0x20,
            LINEAR_TEXTURE_STRIDE_ALIGNMENT => crate::nvn::layout::LINEAR_TEXTURE_STRIDE_ALIGNMENT as i32,
            LINEAR_RENDER_TARGET_STRIDE_ALIGNMENT => crate::nvn::layout::LINEAR_RENDER_TARGET_STRIDE_ALIGNMENT as i32,
            other => match NVN_55_DEVICE_TABLE.get(other as usize) {
                Some(&v) => v as i32,
                None => {
                    println!("[!] nvnDeviceGetInteger: unmapped pname {} (0x{:x}), returning 256 as a generic default", other, other);
                    256
                }
            },
    }
}

/// What the NVN 55.15 driver (BotW 1.8.2's) answers for each device info, as Savage Wind (MIT) read it from the
/// driver's table: every answer for games on API 55 (after their release's known differences), and for older drivers
/// the answer to queries with no value of their own (above). Indices 23 / 24 are the
/// scratch memory scale factors (minimum, recommended), 85 the default per-queue compute memory size.
pub(crate) const NVN_55_DEVICE_TABLE: [u32; 105] = [
    55, 15, 14, 0x10000, 0x100, 8, 0x10, 4, 0x10, 0x20, // 0-9
    0x10, 4, 4, 4, 0x10, 0x20, 0x20, 0x100, 0x100, 4, // 10-19
    8, 0x200, 0x100, 256, 256, 0x1000, 0x20000, 0x10, 0x600, 0x400, // 20-29
    0x40, 0x600, 0xffff, 0xffff, 0xffff, 8, 0x100000, 0x1000, 0x10, 0x1000, // 30-39
    1, 1, 1, 0x40000, 0xf, 0x800, 1, 1, 0x10, 5, // 40-49
    1, 8, 8, 4, 0x20, 256, 0x20, 0x80, 0x1000, 1, // 50-59
    4, 16384, 0x8000000, 2048, 16384, 16384, 1, 1, 1, 1, // 60-69
    5, 1, 1, 1, 1, 1, 1, 0x10, 0x400, 0x20, // 70-79
    0x1000, 0x10000, 0x10000, 0x100, 0x4000, 0x40000, 0x1000, 1, 4, 2, // 80-89
    0, 0x1000, 0x4000, 0x1000, 0x80, 0x20, 0xffff, 1, 0x20, 0x100, // 90-99
    0x10, 0xffff, 0xffff, 0x100, 0x3fff, // 100-104
];

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceGetProcAddress(
    _device: *mut (),
    name: *const c_char,
) -> *const () {
    crate::nvn::coverage::enter();
    if name.is_null() {
        return guest_entry(crate::hle!(hle_nvn_generic_stub()), "(null name)");
    }
    let func_name = CStr::from_ptr(name).to_string_lossy();
    record_hle_call(format!("nvnDeviceGetProcAddress({})", func_name));
    println!("[+] NVN ProcAddress: requested '{}'", func_name);
    guest_entry(resolve_proc(&func_name), &func_name)
}

/// The engine function nvnDeviceGetProcAddress hands out for `func_name` (horizon::sdk's NVN tables).
/// The device functions the bootstrap loader serves are device procs too: newer NVN versions look up
/// nvnDeviceGetProcAddress itself this way.
pub fn resolve_proc(func_name: &str) -> *const () {
    crate::horizon::sdk::nvn_proc(func_name)
        .map(|a| a as *const ())
        .or_else(|| bootstrap_fn(func_name))
        .unwrap_or_else(|| resolve_unimplemented_nvn(func_name))
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceBuilderSetDefaults(b: *mut [u8; 0x40]) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnDeviceBuilderSetDefaults");
    if !b.is_null() {
        std::ptr::write_bytes(b, 0, 1);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceBuilderSetFlags(_b: *mut [u8; 0x40], _flags: i32) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnDeviceBuilderSetFlags");
    if !_b.is_null() {
        std::ptr::write_unaligned(_b as *mut i32, _flags);
    } // for nvnDeviceBuilderGetFlags
      // Debug-layer/validation flags only; no functional effect for us.
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceRegisterFastClearColor(
    _device: usize,
    _color: *const f32,
    _format: i32,
) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnDeviceRegisterFastClearColor");
    fast_clear_format(_format)
}

/// nvnDeviceRegisterFastClearColori / Colorui: as RegisterFastClearColor, for integer clear values.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceRegisterFastClearColorInt(_device: usize, _color: *const i32, format: i32) -> u8 {
    crate::nvn::coverage::enter();
    fast_clear_format(format)
}

/// nvnDeviceRegisterFastClearDepth: a bandwidth hint to the driver; clears here cost the same either way, so every
/// value is accepted (NVN_TRUE, as the driver answers for a value it registered).
#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceRegisterFastClearDepth(_device: usize, _depth: f32) -> u8 {
    crate::nvn::coverage::enter();
    1
}

/// A fast clear colour registration is accepted for formats of more than 16 bits per pixel (nvn.h); the registration
/// itself is a bandwidth hint with no effect here.
fn fast_clear_format(format: i32) -> u8 {
    crate::nvn::layout::format_info(format).is_some_and(|i| i.block_w == 1 && i.bytes > 2) as u8
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceSetWindowOriginMode(_device: usize, mode: i32) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnDeviceSetWindowOriginMode");
    println!(
        "[+] NVN: window origin mode = {} ({})",
        mode,
        if mode == 0 {
            "lower-left"
        } else {
            "upper-left"
        }
    );
    WINDOW_ORIGIN_MODE.store(mode, std::sync::atomic::Ordering::Relaxed);
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceSetDepthMode(_device: usize, mode: i32) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnDeviceSetDepthMode");
    println!(
        "[+] NVN: depth mode = {} ({})",
        mode,
        if mode == 0 {
            "near is -w"
        } else {
            "near is zero"
        }
    );
    DEPTH_MODE.store(mode, std::sync::atomic::Ordering::Relaxed);
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceGetDepthMode(_device: usize) -> i32 {
    crate::nvn::coverage::enter();
    depth_mode()
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceGetWindowOriginMode(_device: usize) -> i32 {
    crate::nvn::coverage::enter();
    window_origin_mode()
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceGetCurrentTimestampInNanoseconds(_device: usize) -> u64 {
    crate::nvn::coverage::enter();
    // Same clock the executor writes into timestamp counters (metal::write_counter).
    crate::platform::clock::now_ns()
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceBuilderGetFlags(b: *const [u8; 0x40]) -> i32 {
    crate::nvn::coverage::enter();
    if b.is_null() {
        0
    } else {
        std::ptr::read_unaligned(b as *const i32)
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceGetTimestampInNanoseconds(
    _device: usize,
    counter: *const u8,
) -> u64 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnDeviceGetTimestampInNanoseconds");
    // Converts the timestamp *in the given NVNcounterData* {u64 counter, u64 timestamp}; the executor
    // (metal::write_counter) already writes nanoseconds there.
    if counter.is_null() {
        return 0;
    }
    std::ptr::read_unaligned(counter.add(8) as *const u64)
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnBootstrapLoader(name: *const c_char) -> *const () {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnBootstrapLoader");
    if name.is_null() {
        return std::ptr::null();
    }
    let func_name = CStr::from_ptr(name).to_string_lossy();
    println!("[+] NVN Bootstrap: Game requested API '{}'", func_name);
    guest_entry(resolve_bootstrap(&func_name), &func_name)
}

/// The engine function nvnBootstrapLoader hands out for `func_name`.
pub fn resolve_bootstrap(func_name: &str) -> *const () {
    bootstrap_fn(func_name).unwrap_or_else(|| resolve_unimplemented_nvn(func_name))
}

/// The functions the bootstrap loader serves itself.
pub(crate) fn bootstrap_fn(func_name: &str) -> Option<*const ()> {
    Some(match func_name {
        "nvnDeviceInitialize" => crate::hle!(hle_nvnDeviceInitialize(_, _)),
        "nvnDeviceGetProcAddress" => crate::hle!(hle_nvnDeviceGetProcAddress(_, _)),
        "nvnDeviceGetInteger" => crate::hle!(hle_nvnDeviceGetInteger(_, _, _)),
        "nvnQueueSubmitCommands" => crate::hle!(hle_nvnQueueSubmitCommands(_, _, _)),
        _ => return None,
    })
}

/// HLE trampolines for the functions the two lookups hand out, by function address (`set_guest_entries`).
pub(crate) static GUEST_ENTRIES: std::sync::OnceLock<std::collections::HashMap<usize, usize>> = std::sync::OnceLock::new();

/// Makes a trampoline (`make`) for every NVN function the game can ask for: the names are the `nvn...` strings in its
/// modules (`images`), which is where its lookups take them from. Trampolines cannot be made later (they are part of
/// the AOT image), and without one an NVN call would run on the game's stack buffer (horizon/thread_stack.rs).
pub fn set_guest_entries(images: &[(usize, usize)], make: &mut dyn FnMut(*const ()) -> usize) {
    let mut map = std::collections::HashMap::new();
    // A trampoline per name, not per function address: linkers fold identical functions on some hosts and not on others,
    // and the trampolines must come out the same on every host (the iOS guest image). Only the names no function
    // implements share one, the generic stub's.
    let stub = crate::hle!(hle_nvn_generic_stub());
    let mut seen = std::collections::HashSet::new();
    for &(start, len) in images {
        let bytes = unsafe { std::slice::from_raw_parts(start as *const u8, len) };
        let mut i = 0;
        while let Some(k) = bytes[i..].windows(3).position(|w| w == b"nvn") {
            let at = i + k;
            let end = bytes[at..].iter().position(|b| !b.is_ascii_alphanumeric()).map_or(bytes.len(), |e| at + e);
            i = end.max(at + 3);
            if end >= bytes.len() || bytes[end] != 0 || (at > 0 && bytes[at - 1] != 0) {
                continue;
            }
            let name = std::str::from_utf8(&bytes[at..end]).unwrap_or("");
            if !seen.insert(name.to_string()) {
                continue;
            }
            let (proc, boot) = (resolve_proc(name), bootstrap_fn(name));
            for f in [Some(proc), boot.filter(|&b| b != proc)].into_iter().flatten() {
                if f == stub {
                    map.entry(f as usize).or_insert_with(|| make(f));
                } else {
                    map.insert(f as usize, make(f));
                }
            }
        }
    }
    map.entry(stub as usize).or_insert_with(|| make(stub));
    println!("[+] NVN: {} functions behind HLE trampolines", map.len());
    let _ = GUEST_ENTRIES.set(map);
}

pub(crate) fn guest_entry(f: *const (), name: &str) -> *const () {
    match GUEST_ENTRIES.get().and_then(|m| m.get(&(f as usize))) {
        Some(&t) => t as *const (),
        None => {
            eprintln!("[!] NVN: {name} ({:p}) has no HLE trampoline; it runs on the game's stack", f);
            f
        }
    }
}

pub(crate) unsafe extern "C" fn hle_nvnDeviceInitialize(_device: *mut (), _params: *const ()) -> bool {
    crate::nvn::coverage::enter();
    println!("[+] NVN: Initialized virtual Tegra X1 device on Apple Silicon Metal");
    true
}
