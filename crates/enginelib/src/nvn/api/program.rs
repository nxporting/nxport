// NVN programs and the glslc compiler entry points (compiling is not supported: games ship compiled shaders).

use super::*;

// NVNprogram is an opaque `char reserved[128]` in NVN, so the layout inside is ours to define. Games treat a false
// return from SetShaders as an unusable shader: TotK 1.1.2's shader-init path (main+0x2477140, per ShaderVariation while
// loading a BNSH) then falls through to the next binary / IR / source probe and, with none left, reaches the
// compiler-inserted null dereference at main+0x51400. Initialize and SetShaders must succeed.
#[repr(C)]
pub struct NvnProgram {
    device: usize,
    stage_count: u32,
    initialized: u32,
    // First stage's NVNshaderData {data address, control pointer}. NVNshaderData
    // and NVNshaderDataExt both begin with these two words; the Ext stride isn't
    // part of the public header, so only the first entry is recorded.
    first_stage_data: u64,
    first_stage_control: u64,
    sample_shading: u32,
    _reserved: [u8; 0x80 - 40],
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnProgramInitialize(p: *mut NvnProgram, device: usize) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnProgramInitialize");
    if p.is_null() {
        return 0;
    }
    std::ptr::write_bytes(p, 0, 1);
    (*p).device = device;
    (*p).initialized = 1;
    1
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnProgramFinalize(p: *mut NvnProgram) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnProgramFinalize");
    if !p.is_null() {
        PROGRAM_STAGES.lock().unwrap().remove(&(p as usize));
        std::ptr::write_bytes(p, 0, 1);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnProgramSetDebugLabel(_p: *mut NvnProgram, _label: *const c_char) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnProgramSetDebugLabel");
}

/// The stages (code, control section) program `p` was last given (frame captures).
pub fn program_stages(p: usize) -> Vec<(u64, u64)> {
    PROGRAM_STAGES.lock().unwrap().get(&p).cloned().unwrap_or_default()
}

pub(crate) static PROGRAM_STAGES: std::sync::LazyLock<StdMutex<rustc_hash::FxHashMap<usize, Vec<(u64, u64)>>>> =
    std::sync::LazyLock::new(|| StdMutex::new(rustc_hash::FxHashMap::default()));

/// A stage's control section as the engine keeps it: the driver reads the control section while nvnProgramSetShaders
/// runs, so the game may free it afterwards (Cuphead's Unity does: its blur weights, in the constant bank the control
/// section locates, read as garbage). Copied once per distinct content, so the same shader keeps one address.
unsafe fn retained_control(control: u64) -> u64 {
    if control < 0x1_0000_0000 || *(control as *const u32) != 0x9876_1234 {
        return control;
    }
    let len = *((control + 0x20) as *const u32) as usize;
    if !(0x20..=0x10_0000).contains(&len) {
        return control;
    }
    static COPIES: std::sync::Mutex<Option<std::collections::HashMap<Box<[u8]>, u64>>> = std::sync::Mutex::new(None);
    let bytes = std::slice::from_raw_parts(control as *const u8, len);
    let mut g = COPIES.lock().unwrap();
    let map = g.get_or_insert_with(Default::default);
    if let Some(&p) = map.get(bytes) {
        return p;
    }
    // Never freed: programs and the backends' caches keep the address for the process's life. 8-byte aligned, for the
    // readers' aligned loads; zero-padded to 0x800 bytes, as readers take fixed spans (Vulkan's guest_ctrl 0x780, Metal
    // 0x400). In guest-visible memory, which frame captures record.
    let Some(copy) = control_copy_space(len.max(0x800).next_multiple_of(8)) else { return control };
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), copy as *mut u8, len);
    map.insert(bytes.into(), copy as u64);
    copy as u64
}

/// `len` zeroed bytes for a kept control section, from engine regions filled one after another (called under
/// retained_control's lock).
unsafe fn control_copy_space(len: usize) -> Option<usize> {
    const CHUNK: usize = 0x40000;
    static NEXT: std::sync::Mutex<(usize, usize)> = std::sync::Mutex::new((0, 0));
    let mut next = NEXT.lock().unwrap();
    if next.1 - next.0 < len {
        let size = len.max(CHUNK);
        let base = crate::horizon::os::memory::engine_region(size)?;
        *next = (base, base + size);
    }
    let p = next.0;
    next.0 += len;
    Some(p)
}

#[derive(Clone, Copy, PartialEq)]
enum StageKind {
    Compute,
    /// The shader header's stage: 1 vertex, 2 and 3 tessellation, 4 geometry, 5 fragment.
    Graphics(u32),
}

/// What a shader is for, from its code's and control section's headers. None when they do not say.
unsafe fn stage_kind(s: &crate::gpu::ShaderStage) -> Option<StageKind> {
    if s.data < 0x1_0000_0000 {
        return None;
    }
    let magic = *(s.data as *const u32);
    if magic == 0x1234_5679 {
        return Some(StageKind::Compute);
    }
    // Code without a preamble: a compute shader's control section has its workgroup size.
    if magic != 0x1234_5678 {
        let control = s.control >= 0x1_0000_0000 && *(s.control as *const u32) == 0x9876_1234;
        return (control && *((s.control + 0x748) as *const u32) > 0).then_some(StageKind::Compute);
    }
    match std::ptr::read_unaligned((s.data + 0x30) as *const u32) >> 10 & 0xF {
        k @ 1..=5 => Some(StageKind::Graphics(k)),
        _ => None,
    }
}

/// nvnProgramSetShaders: fails, as NVN does, for two shaders of one stage and for a compute shader beside graphics ones.
pub(crate) unsafe fn program_set_shaders(
    p: *mut NvnProgram,
    count: i32,
    stages: *const u64,
    stride_words: usize,
) -> u8 {
    if p.is_null() || (*p).initialized == 0 || count < 0 || (count > 0 && stages.is_null()) {
        return 0;
    }
    // NVNshaderData is {data, control} (2 words); NVNshaderDataExt adds a debug-hash pointer (3 words).
    let list: Vec<crate::gpu::ShaderStage> = (0..count as usize)
        .map(|i| crate::gpu::ShaderStage {
            data: std::ptr::read_unaligned(stages.add(i * stride_words)),
            control: retained_control(std::ptr::read_unaligned(stages.add(i * stride_words + 1))),
        })
        .collect();
    let kinds: Vec<Option<StageKind>> = list.iter().map(|s| stage_kind(s)).collect();
    let twice = kinds.iter().enumerate().any(|(i, k)| k.is_some() && kinds[..i].contains(k));
    let compute = kinds.contains(&Some(StageKind::Compute));
    if twice || (compute && kinds.iter().any(|k| matches!(k, Some(StageKind::Graphics(_))))) {
        return 0;
    }
    (*p).stage_count = count as u32;
    if let Some(first) = list.first() {
        (*p).first_stage_data = first.data;
        (*p).first_stage_control = first.control;
    }
    PROGRAM_STAGES.lock().unwrap().insert(p as usize, list.iter().map(|s| (s.data, s.control)).collect());
    crate::gpu::backend().set_program(p as usize, &list);
    1
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnProgramSetShaders(
    p: *mut NvnProgram,
    count: i32,
    stages: *const u64,
) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnProgramSetShaders");
    program_set_shaders(p, count, stages, 2)
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnProgramSetShadersExt(
    p: *mut NvnProgram,
    count: i32,
    stages: *const u64,
) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnProgramSetShadersExt");
    program_set_shaders(p, count, stages, 3)
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnProgramSetSubroutineLinkage(
    p: *mut NvnProgram,
    _count: i32,
    _maps: *const (),
) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnProgramSetSubroutineLinkage");
    if p.is_null() || (*p).initialized == 0 {
        0
    } else {
        1
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnProgramSetSampleShading(p: *mut NvnProgram, enable_raw: u32) {
    crate::nvn::coverage::enter();
    // Narrow arguments: only their low bits are defined (AAPCS64 callers do not extend them).
    let enable = enable_raw as u8;
    record_hle_call("hle_nvnProgramSetSampleShading");
    if !p.is_null() {
        (*p).sample_shading = enable as u32;
    }
}

// The GLSLC online shader compiler. Shaders are translated ahead of time, so these report failure or do nothing.
#[no_mangle]
pub unsafe extern "C" fn hle_glslcInitialize(_options: *const ()) -> i32 {
    0
}

#[no_mangle]
pub unsafe extern "C" fn hle_glslcFinalize() {}

#[no_mangle]
pub unsafe extern "C" fn hle_glslcCompile(_input: *const (), _output: *mut ()) -> i32 {
    -1
}

#[no_mangle]
pub unsafe extern "C" fn hle_glslcCompilePreSpecialized(
    _input: *const (),
    _output: *mut (),
) -> i32 {
    -1
}

#[no_mangle]
pub unsafe extern "C" fn hle_glslcCompileSpecialized(_input: *const (), _output: *mut ()) -> i32 {
    -1
}

#[no_mangle]
pub unsafe extern "C" fn hle_glslcGetVersion() -> u32 {
    0
}

#[no_mangle]
pub unsafe extern "C" fn hle_glslcSetAllocator(_alloc: *const ()) {}

#[no_mangle]
pub unsafe extern "C" fn hle_glslcGetDefaultOptions(out: *mut u8, len: usize) {
    if !out.is_null() && len > 0 {
        std::ptr::write_bytes(out, 0, len);
    }
}
