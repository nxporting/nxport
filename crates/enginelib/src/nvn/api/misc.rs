// NVN entry points with no drawing effect: object finalization, debug and checkpoint services, GL interop, and the
// builder queries the other modules do not keep state for.

use super::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

fn note_once(key: &'static str, msg: &str) {
    static SEEN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut s = SEEN.lock().unwrap();
    if !s.contains(&key) {
        s.push(key);
        println!("[!] NVN: {msg}");
    }
}

// The device is shared by every NVN device object the game makes; nothing is released with one.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceFinalize(_device: usize) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnDeviceFinalize");
}

// A command handle names a recorded list the engine keeps until the game finalizes the handle.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceFinalizeCommandHandle(_device: usize, handle: u64) {
    crate::nvn::coverage::enter();
    super::command_buffer::finalize_command_list(handle);
    record_hle_call("hle_nvnDeviceFinalizeCommandHandle");
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceGenerateDebugDomainId(_device: usize, _name: *const c_char) -> u32 {
    crate::nvn::coverage::enter();
    static NEXT: AtomicU32 = AtomicU32::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

// The debug layer is absent (nvnDeviceGetInteger reports no debug layer), so no callback is ever called and no debugger
// is attached.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceInstallDebugCallback(_device: usize, _callback: usize, _data: usize, _enable: u32) {
    crate::nvn::coverage::enter();
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceIsExternalDebuggerAttached(_device: usize) -> u8 {
    crate::nvn::coverage::enter();
    0
}

// Checkpoints need the debug layer: the calls report that they did not take effect.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceSetAutomaticCheckpointsByDebugGroup(_device: usize, _domain: u32, _group: *const c_char) -> u8 {
    crate::nvn::coverage::enter();
    0
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceSetCheckpointsFlag(_device: usize, _value: i32) -> u8 {
    crate::nvn::coverage::enter();
    0
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceSetIntermediateShaderCache(_device: usize, _entries: i32) {
    crate::nvn::coverage::enter();
}

// The engine keeps no database of debug objects.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnDeviceWalkDebugDatabase(_device: usize, _kind: i32, _callback: usize, _user: usize) {
    crate::nvn::coverage::enter();
}

// A debug id is unique per object: its address.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnObjectGetDebugID(object: usize) -> u64 {
    crate::nvn::coverage::enter();
    object as u64
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnProgramGetSubtileSize(_program: usize) -> i32 {
    crate::nvn::coverage::enter();
    note_once(
        "subtile-size",
        "nvnProgramGetSubtileSize answers 0: the size is chosen by the console's GPU driver and no backend has an equivalent",
    );
    0
}

fn lod_snaps() -> &'static Mutex<std::collections::HashMap<usize, f32>> {
    static M: std::sync::OnceLock<Mutex<std::collections::HashMap<usize, f32>>> = std::sync::OnceLock::new();
    M.get_or_init(Default::default)
}

/// A sampler builder's LOD snap (kept apart: the builder object has no spare bytes in this layout).
#[no_mangle]
pub unsafe extern "C" fn hle_nvnSamplerBuilderSetLodSnap(builder: usize, snap: f32) {
    crate::nvn::coverage::enter();
    lod_snaps().lock().unwrap().insert(builder, snap);
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnSamplerBuilderGetLodSnap(builder: usize) -> f32 {
    crate::nvn::coverage::enter();
    lod_snaps().lock().unwrap().get(&builder).copied().unwrap_or(0.0)
}

/// SetDefaults of a sampler builder: no snapping.
pub(crate) fn lod_snap_reset(builder: usize) {
    lod_snaps().lock().unwrap().remove(&builder);
}

/// A sampler made from `builder`: a snap above zero changes the sampled LOD slightly, which neither backend can do.
pub(crate) fn lod_snap_note(builder: usize) {
    if lod_snaps().lock().unwrap().get(&builder).is_some_and(|&s| s > 0.0) {
        note_once("lod-snap", "sampler LOD snap is not applied (neither Metal nor Vulkan samplers can snap the LOD)");
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnTextureBuilderGetPackagedTextureData(b: *const NvnTextureBuilder) -> usize {
    crate::nvn::coverage::enter();
    if b.is_null() { 0 } else { (*b).packaged_data }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnTextureBuilderGetPackagedTextureLayout(b: *const NvnTextureBuilder, out: *mut [u8; 8]) -> u8 {
    crate::nvn::coverage::enter();
    if b.is_null() || (*b).has_packaged_layout == 0 {
        return 0;
    }
    if !out.is_null() {
        *out = (*b).packaged_layout;
    }
    1
}

const FORMAT_STENCIL8: i32 = 0x31;
const FORMAT_DEPTH16: i32 = 0x32;
const FORMAT_DEPTH24: i32 = 0x33;
const FORMAT_DEPTH24_STENCIL8: i32 = 0x35;
const FORMAT_DEPTH32F_STENCIL8: i32 = 0x36;
const TARGET_BUFFER: i32 = 0xA;
const FLAGS_LINEAR: i32 = 0x10 | 0x40;

/// NVNrawStorageClass of a texture of this target, format and flags.
pub(crate) fn raw_storage_class(target: i32, format: i32, flags: i32) -> i32 {
    if target == TARGET_BUFFER || flags & FLAGS_LINEAR != 0 {
        return 1;
    }
    match format {
        FORMAT_STENCIL8 | FORMAT_DEPTH16 => 3,
        FORMAT_DEPTH24 | FORMAT_DEPTH24_STENCIL8 => 4,
        FORMAT_DEPTH32F_STENCIL8 => 5,
        _ => 2,
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnTextureBuilderGetRawStorageClass(b: *const NvnTextureBuilder) -> i32 {
    crate::nvn::coverage::enter();
    if b.is_null() { 0 } else { raw_storage_class((*b).target, (*b).format, (*b).flags) }
}

// No sparse textures: no level is tiled (numTiledLevels 0), the tile size fields are zero.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnTextureBuilderGetSparseTileLayout(_b: usize, layout: *mut [i32; 8]) {
    crate::nvn::coverage::enter();
    if !layout.is_null() {
        *layout = [0; 8];
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnTextureBuilderSetGLTextureName(b: *mut NvnTextureBuilder, name: u32) {
    crate::nvn::coverage::enter();
    if !b.is_null() {
        (*b).gl_name = name;
    }
    if name != 0 {
        note_once("gl-texture", "a GL texture as an NVN texture's source is not supported (there is no GL context)");
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnTextureBuilderGetGLTextureName(b: *const NvnTextureBuilder) -> u32 {
    crate::nvn::coverage::enter();
    if b.is_null() { 0 } else { (*b).gl_name }
}

const SYNC_INTEROP_INVALID: i32 = 4;

#[no_mangle]
pub unsafe extern "C" fn hle_nvnSyncCreateGLSync(_sync: usize, _gl_sync: *mut u64) -> i32 {
    crate::nvn::coverage::enter();
    note_once("gl-sync", "NVN / GL sync interop is not supported (there is no GL context)");
    SYNC_INTEROP_INVALID
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnSyncInitializeFromFencedGLSync(_sync: usize, _device: usize, _gl_sync: usize, status: *mut i32) -> u8 {
    crate::nvn::coverage::enter();
    note_once("gl-sync", "NVN / GL sync interop is not supported (there is no GL context)");
    if !status.is_null() {
        *status = SYNC_INTEROP_INVALID;
    }
    0
}

// The game's window is the engine's own; nvnWindowBuilderSetNativeWindow keeps nothing.
#[no_mangle]
pub unsafe extern "C" fn hle_nvnWindowGetNativeWindow(_window: usize) -> usize {
    crate::nvn::coverage::enter();
    0
}
