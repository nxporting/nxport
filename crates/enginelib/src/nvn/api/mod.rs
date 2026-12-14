// NVN entry points: the device, memory pools, buffers, textures, samplers, programs, command buffers (recorded into
// crate::nvn::cmd lists), queues and windows. Submits and presents go to the GPU backend (crate::gpu::metal).
#![allow(non_snake_case)]

use crate::horizon::hle::{hle_sleep_ns, log_timestamps};
use crate::horizon::call_log::{guest_chain, record_hle_call};
use crate::horizon::os::memory::release_address_region;
use std::ffi::CStr;
use std::os::raw::c_char;
use std::sync::{Mutex as StdMutex, OnceLock};

mod device;
mod memory_pool;
mod command_buffer;
mod buffer;
mod texture;
mod sampler;
mod window;
mod queue;
mod program;
mod pools;
mod sync;
pub(crate) use device::*;
pub(crate) use memory_pool::*;
pub(crate) use command_buffer::*;
pub(crate) use buffer::*;
pub(crate) use texture::*;
pub(crate) use sampler::*;
pub(crate) use window::*;
pub(crate) use queue::*;
pub(crate) use program::*;
pub(crate) use pools::*;
pub(crate) use sync::*;

thread_local! {
    static POOL_CACHE: std::cell::RefCell<PoolCache> = const { std::cell::RefCell::new(PoolCache { gen: 0, entries: [(0, 0, false); 8], next: 0 }) };
}

thread_local! {
    static CAPTURE: std::cell::RefCell<Option<Capture>> = const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// capture_note writes notes (only while a port is compared with the game).
    static NOTES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

macro_rules! nvn_command_recorders {
    ($($fn_name:ident => $nvn_name:literal),+ $(,)?) => {
        $(
            #[no_mangle]
            pub unsafe extern "C" fn $fn_name(cmd: *mut NvnCommandBuffer, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64) {
                record_generic($nvn_name, cmd, a1, a2, a3, a4, a5);
            }
        )+
    };
}

nvn_command_recorders! {
    hle_nvnCommandBufferBarrier => "nvnCommandBufferBarrier",
    hle_nvnCommandBufferBeginTransformFeedback => "nvnCommandBufferBeginTransformFeedback",
    hle_nvnCommandBufferBindCoverageModulationTable => "nvnCommandBufferBindCoverageModulationTable",
    hle_nvnCommandBufferBindImage => "nvnCommandBufferBindImage",
    hle_nvnCommandBufferBindImages => "nvnCommandBufferBindImages",
    hle_nvnCommandBufferBindImagesDeferred => "nvnCommandBufferBindImagesDeferred",
    hle_nvnCommandBufferBindSeparateSampler => "nvnCommandBufferBindSeparateSampler",
    hle_nvnCommandBufferBindSeparateSamplers => "nvnCommandBufferBindSeparateSamplers",
    hle_nvnCommandBufferBindSeparateSamplersDeferred => "nvnCommandBufferBindSeparateSamplersDeferred",
    hle_nvnCommandBufferBindSeparateTexture => "nvnCommandBufferBindSeparateTexture",
    hle_nvnCommandBufferBindSeparateTextures => "nvnCommandBufferBindSeparateTextures",
    hle_nvnCommandBufferBindSeparateTexturesDeferred => "nvnCommandBufferBindSeparateTexturesDeferred",
    hle_nvnCommandBufferBindStorageBuffer => "nvnCommandBufferBindStorageBuffer",
    hle_nvnCommandBufferBindStorageBuffers => "nvnCommandBufferBindStorageBuffers",
    hle_nvnCommandBufferBindStorageBuffersDeferred => "nvnCommandBufferBindStorageBuffersDeferred",
    hle_nvnCommandBufferBindTextures => "nvnCommandBufferBindTextures",
    hle_nvnCommandBufferBindTexturesDeferred => "nvnCommandBufferBindTexturesDeferred",
    hle_nvnCommandBufferBindTransformFeedbackBuffer => "nvnCommandBufferBindTransformFeedbackBuffer",
    hle_nvnCommandBufferBindTransformFeedbackBuffers => "nvnCommandBufferBindTransformFeedbackBuffers",
    hle_nvnCommandBufferBindUniformBuffers => "nvnCommandBufferBindUniformBuffers",
    hle_nvnCommandBufferBindUniformBuffersDeferred => "nvnCommandBufferBindUniformBuffersDeferred",
    hle_nvnCommandBufferBindVertexBuffers => "nvnCommandBufferBindVertexBuffers",
    hle_nvnCommandBufferClearBuffer => "nvnCommandBufferClearBuffer",
    hle_nvnCommandBufferClearColori => "nvnCommandBufferClearColori",
    hle_nvnCommandBufferClearColorui => "nvnCommandBufferClearColorui",
    hle_nvnCommandBufferClearTexture => "nvnCommandBufferClearTexture",
    hle_nvnCommandBufferClearTexturei => "nvnCommandBufferClearTexturei",
    hle_nvnCommandBufferClearTextureui => "nvnCommandBufferClearTextureui",
    hle_nvnCommandBufferCopyBufferToBuffer => "nvnCommandBufferCopyBufferToBuffer",
    hle_nvnCommandBufferCopyBufferToTexture => "nvnCommandBufferCopyBufferToTexture",
    hle_nvnCommandBufferCopyCommands => "nvnCommandBufferCopyCommands",
    hle_nvnCommandBufferCopyTextureToBuffer => "nvnCommandBufferCopyTextureToBuffer",
    hle_nvnCommandBufferCopyTextureToTexture => "nvnCommandBufferCopyTextureToTexture",
    hle_nvnCommandBufferDiscardColor => "nvnCommandBufferDiscardColor",
    hle_nvnCommandBufferDiscardDepthStencil => "nvnCommandBufferDiscardDepthStencil",
    hle_nvnCommandBufferDispatchCompute => "nvnCommandBufferDispatchCompute",
    hle_nvnCommandBufferDispatchComputeIndirect => "nvnCommandBufferDispatchComputeIndirect",
    hle_nvnCommandBufferDownsample => "nvnCommandBufferDownsample",
    hle_nvnCommandBufferDownsampleTextureView => "nvnCommandBufferDownsampleTextureView",
    hle_nvnCommandBufferDrawArraysIndirect => "nvnCommandBufferDrawArraysIndirect",
    hle_nvnCommandBufferDrawArraysInstanced => "nvnCommandBufferDrawArraysInstanced",
    hle_nvnCommandBufferDrawElementsIndirect => "nvnCommandBufferDrawElementsIndirect",
    hle_nvnCommandBufferDrawElementsInstanced => "nvnCommandBufferDrawElementsInstanced",
    hle_nvnCommandBufferDrawTexture => "nvnCommandBufferDrawTexture",
    hle_nvnCommandBufferDrawTransformFeedback => "nvnCommandBufferDrawTransformFeedback",
    hle_nvnCommandBufferEndTransformFeedback => "nvnCommandBufferEndTransformFeedback",
    hle_nvnCommandBufferFenceSync => "nvnCommandBufferFenceSync",
    hle_nvnCommandBufferInsertCheckpointDynamic => "nvnCommandBufferInsertCheckpointDynamic",
    hle_nvnCommandBufferInsertCheckpointStatic => "nvnCommandBufferInsertCheckpointStatic",
    hle_nvnCommandBufferInsertDebugMarker => "nvnCommandBufferInsertDebugMarker",
    hle_nvnCommandBufferInsertDebugMarkerDynamic => "nvnCommandBufferInsertDebugMarkerDynamic",
    hle_nvnCommandBufferInsertDebugMarkerStatic => "nvnCommandBufferInsertDebugMarkerStatic",
    hle_nvnCommandBufferMultiDrawArraysIndirectCount => "nvnCommandBufferMultiDrawArraysIndirectCount",
    hle_nvnCommandBufferMultiDrawElementsIndirectCount => "nvnCommandBufferMultiDrawElementsIndirectCount",
    hle_nvnCommandBufferOverrideSubtileSize => "nvnCommandBufferOverrideSubtileSize",
    hle_nvnCommandBufferPauseTransformFeedback => "nvnCommandBufferPauseTransformFeedback",
    hle_nvnCommandBufferPopDebugGroup => "nvnCommandBufferPopDebugGroup",
    hle_nvnCommandBufferPopDebugGroupId => "nvnCommandBufferPopDebugGroupId",
    hle_nvnCommandBufferPushDebugGroup => "nvnCommandBufferPushDebugGroup",
    hle_nvnCommandBufferPushDebugGroupDynamic => "nvnCommandBufferPushDebugGroupDynamic",
    hle_nvnCommandBufferPushDebugGroupStatic => "nvnCommandBufferPushDebugGroupStatic",
    hle_nvnCommandBufferReportCounter => "nvnCommandBufferReportCounter",
    hle_nvnCommandBufferReportValue => "nvnCommandBufferReportValue",
    hle_nvnCommandBufferResetCounter => "nvnCommandBufferResetCounter",
    hle_nvnCommandBufferResolveDepthBuffer => "nvnCommandBufferResolveDepthBuffer",
    hle_nvnCommandBufferRestoreZCullData => "nvnCommandBufferRestoreZCullData",
    hle_nvnCommandBufferResumeTransformFeedback => "nvnCommandBufferResumeTransformFeedback",
    hle_nvnCommandBufferSaveZCullData => "nvnCommandBufferSaveZCullData",
    hle_nvnCommandBufferSetColorReductionEnable => "nvnCommandBufferSetColorReductionEnable",
    hle_nvnCommandBufferSetColorReductionThresholds => "nvnCommandBufferSetColorReductionThresholds",
    hle_nvnCommandBufferSetCommandMemoryCallbackEnabled => "nvnCommandBufferSetCommandMemoryCallbackEnabled",
    hle_nvnCommandBufferSetConservativeRasterDilate => "nvnCommandBufferSetConservativeRasterDilate",
    hle_nvnCommandBufferSetConservativeRasterEnable => "nvnCommandBufferSetConservativeRasterEnable",
    hle_nvnCommandBufferSetControlMemoryCallbackEnabled => "nvnCommandBufferSetControlMemoryCallbackEnabled",
    hle_nvnCommandBufferSetCopyImageStride => "nvnCommandBufferSetCopyImageStride",
    hle_nvnCommandBufferSetCopyRowStride => "nvnCommandBufferSetCopyRowStride",
    hle_nvnCommandBufferSetDebugLabel => "nvnCommandBufferSetDebugLabel",
    hle_nvnCommandBufferSetDepthBounds => "nvnCommandBufferSetDepthBounds",
    hle_nvnCommandBufferSetInnerTessellationLevels => "nvnCommandBufferSetInnerTessellationLevels",
    hle_nvnCommandBufferSetMemoryCallback => "nvnCommandBufferSetMemoryCallback",
    hle_nvnCommandBufferSetMemoryCallbackData => "nvnCommandBufferSetMemoryCallbackData",
    hle_nvnCommandBufferSetOuterTessellationLevels => "nvnCommandBufferSetOuterTessellationLevels",
    hle_nvnCommandBufferSetPatchSize => "nvnCommandBufferSetPatchSize",
    hle_nvnCommandBufferSetPointSize => "nvnCommandBufferSetPointSize",
    hle_nvnCommandBufferSetPolygonOffsetClamp => "nvnCommandBufferSetPolygonOffsetClamp",
    hle_nvnCommandBufferSetProgramSubroutines => "nvnCommandBufferSetProgramSubroutines",
    hle_nvnCommandBufferSetProvokingVertexMode => "nvnCommandBufferSetProvokingVertexMode",
    hle_nvnCommandBufferSetRenderEnable => "nvnCommandBufferSetRenderEnable",
    hle_nvnCommandBufferSetRenderEnableConditional => "nvnCommandBufferSetRenderEnableConditional",
    hle_nvnCommandBufferSetSampleMask => "nvnCommandBufferSetSampleMask",
    hle_nvnCommandBufferSetShaderScratchMemory => "nvnCommandBufferSetShaderScratchMemory",
    hle_nvnCommandBufferSetStencilCullCriteria => "nvnCommandBufferSetStencilCullCriteria",
    hle_nvnCommandBufferSetStencilMask => "nvnCommandBufferSetStencilMask",
    hle_nvnCommandBufferSetStencilRef => "nvnCommandBufferSetStencilRef",
    hle_nvnCommandBufferSetStencilValueMask => "nvnCommandBufferSetStencilValueMask",
    hle_nvnCommandBufferSetSubpixelPrecisionBias => "nvnCommandBufferSetSubpixelPrecisionBias",
    hle_nvnCommandBufferSetTiledCacheAction => "nvnCommandBufferSetTiledCacheAction",
    hle_nvnCommandBufferSetTiledCacheTileSize => "nvnCommandBufferSetTiledCacheTileSize",
    hle_nvnCommandBufferSetViewportSwizzles => "nvnCommandBufferSetViewportSwizzles",
    hle_nvnCommandBufferSetZCullZF32CompressionEnable => "nvnCommandBufferSetZCullZF32CompressionEnable",
    hle_nvnCommandBufferSignalEvent => "nvnCommandBufferSignalEvent",
    hle_nvnCommandBufferTiledDownsample => "nvnCommandBufferTiledDownsample",
    hle_nvnCommandBufferTiledDownsampleTextureView => "nvnCommandBufferTiledDownsampleTextureView",
    hle_nvnCommandBufferWaitEvent => "nvnCommandBufferWaitEvent",
    hle_nvnCommandBufferWaitSync => "nvnCommandBufferWaitSync",
}

const _: () = assert!(std::mem::size_of::<NvnTextureBuilder>() <= 0x80);

const _: () = assert!(std::mem::size_of::<NvnTexture>() == 0x80);

const _: () = assert!(std::mem::size_of::<NvnTextureView>() == 0x10);

const _: () = assert!(std::mem::size_of::<NvnSamplerBuilder>() == 0x40);

const _: () = assert!(std::mem::size_of::<NvnSampler>() <= 0x40);

#[no_mangle]
pub unsafe extern "C" fn hle_nvn_noop_setter(_obj: usize, _a: usize, _b: usize) {}

/// The Get*MemorySize / GetCommandFlushThreshold getters return whether the value was set (nonzero here).
unsafe fn queue_size_out(v: usize, out: *mut i32) -> u8 {
    if !out.is_null() {
        *out = v as i32;
    }
    (v != 0) as u8
}

const _: () = assert!(std::mem::size_of::<NvnProgram>() == 0x80);

const fn pool_slot_key(pool: u32, id: i32) -> i32 {
    ((pool << 20) as i32) | id
}

const _: () = assert!(std::mem::size_of::<NvnQueueBuilder>() <= 0x40);

// Every HLE struct is written over a guest-allocated NVN object; it must fit inside the real object (NVN object sizes),
// or writing it would overwrite whatever the game placed next to it.
const _: () = {
    use std::mem::size_of;
    assert!(size_of::<NvnMemoryPoolBuilder>() <= 64);
    assert!(size_of::<NvnMemoryPool>() <= 256);
    assert!(size_of::<NvnCommandBuffer>() <= 160);
    assert!(size_of::<NvnBufferBuilder>() <= 64);
    assert!(size_of::<NvnBuffer>() <= 48);
    assert!(size_of::<NvnTextureBuilder>() <= 128);
    assert!(size_of::<NvnTexture>() <= 128);
    assert!(size_of::<NvnTextureView>() <= 16);
    assert!(size_of::<NvnSamplerBuilder>() <= 64);
    assert!(size_of::<NvnSampler>() <= 64);
    assert!(size_of::<NvnProgram>() <= 128);
    assert!(size_of::<NvnTexturePool>() <= 32);
    assert!(size_of::<NvnSamplerPool>() <= 32);
    assert!(size_of::<NvnSync>() <= 64);
    assert!(size_of::<NvnEvent>() <= 64);
    assert!(size_of::<NvnWindowBuilder>() <= 64);
    assert!(size_of::<NvnWindow>() <= 384);
    assert!(size_of::<NvnQueueBuilder>() <= 64);
    assert!(size_of::<NvnQueue>() <= 8192);
};

/// Sizes of HLE tables that could grow over a session (--log-sizes).
pub fn debug_table_sizes() -> String {
    format!("snapshots {} by_storage {} pool_textures {} command_lists {} location_handles {} cmd_memory_lists {} dirty_textures {} evicted_class {}",
        TEX_SNAPSHOTS.read().unwrap().as_ref().map_or(0, |m| m.len()),
        TEX_BY_STORAGE.lock().unwrap().as_ref().map_or(0, |m| m.len()),
        POOL_TEXTURES.lock().unwrap().as_ref().map_or(0, |m| m.len()),
        COMMAND_LISTS.read().unwrap().len(),
        LOCATION_HANDLES.lock().unwrap().len(),
        COMMAND_MEMORY.lock().unwrap().lists.len(),
        DIRTY_TEXTURES.lock().unwrap().len(),
        EVICTED_CLASS.lock().unwrap().len())
}

/// The frontend state the backend consults while it runs recorded commands (frame captures, capture/format.rs).
pub(crate) fn export_frontend() -> crate::capture::format::Frontend {
    use crate::capture::format::{pod_bytes, PoolTexture};
    use std::sync::atomic::Ordering::Relaxed;
    let flags = MEMORY_POOL_FLAGS.lock().unwrap().clone();
    let pools = MEMORY_POOLS
        .lock()
        .unwrap()
        .iter()
        .map(|(&b, &s)| (b as u64, s as u64, flags.get(&b).copied().unwrap_or(0)))
        .collect();
    let virtual_maps = VIRTUAL_MAPS.lock().unwrap().iter().map(|&(v, s, p)| (v as u64, s as u64, p as u64)).collect();
    // Stand-in copies (resolve_texture_ref, lookup_pool_texture) are host objects of this process: a replay makes its own.
    let mut copies: std::collections::HashSet<usize> = Default::default();
    let mut history = Vec::new();
    if let Some(h) = TEX_HISTORY.lock().unwrap().as_ref() {
        copies.extend(h.copies.values().map(|b| &**b as *const NvnTexture as usize));
        history = h.order.iter().filter_map(|g| h.by_gen.get(g).map(|t| (*g, pod_bytes(t)))).collect();
    }
    let pool_textures: Vec<PoolTexture> = POOL_TEXTURES
        .lock()
        .unwrap()
        .as_ref()
        .map(|m| {
            m.iter()
                .map(|(&id, s)| {
                    if let Some(c) = &s.copy {
                        copies.insert(&**c as *const NvnTexture as usize);
                    }
                    PoolTexture {
                        id,
                        obj: s.obj as u64,
                        gen: s.gen,
                        state: pod_bytes(&s.state),
                        view: s.view.as_ref().map(pod_bytes),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let textures = TEX_SNAPSHOTS
        .read()
        .unwrap()
        .as_ref()
        .map(|m| {
            m.iter()
                .filter(|(a, _)| !copies.contains(a))
                .map(|(&a, (g, t))| (a as u64, *g, pod_bytes(t)))
                .collect()
        })
        .unwrap_or_default();
    let indexed = TEX_BY_STORAGE
        .lock()
        .unwrap()
        .as_ref()
        .map(|m| m.values().flatten().map(|&a| a as u64).collect())
        .unwrap_or_default();
    let pool_samplers = POOL_SAMPLERS
        .get()
        .map(|m| m.lock().unwrap().iter().map(|(&id, d)| (id, *d)).collect())
        .unwrap_or_default();
    let programs = PROGRAM_STAGES.lock().unwrap().iter().map(|(&p, v)| (p as u64, v.clone())).collect();
    crate::capture::format::Frontend {
        pools,
        virtual_maps,
        textures,
        indexed,
        history,
        next_gen: TEX_GENERATION.load(Relaxed),
        max_texture_span: MAX_TEXTURE_SPAN.load(Relaxed) as u64,
        pool_textures,
        pool_samplers,
        programs,
        window_origin_mode: window_origin_mode(),
        depth_mode: depth_mode(),
    }
}

/// Installs exported frontend state (a capture replay, before anything is submitted); hands the programs to the backend.
pub(crate) fn import_frontend(f: &crate::capture::format::Frontend) {
    use crate::capture::format::from_pod;
    use std::sync::atomic::Ordering::Relaxed;
    {
        let mut pools = MEMORY_POOLS.lock().unwrap();
        let mut flags = MEMORY_POOL_FLAGS.lock().unwrap();
        for &(b, s, fl) in &f.pools {
            pools.insert(b as usize, s as usize);
            flags.insert(b as usize, fl);
        }
    }
    *VIRTUAL_MAPS.lock().unwrap() = f.virtual_maps.iter().map(|&(v, s, p)| (v as usize, s as usize, p as usize)).collect();
    VIRTUAL_MAPS_EMPTY.store(f.virtual_maps.is_empty(), std::sync::atomic::Ordering::Release);
    bump_pools_gen();
    *TEX_SNAPSHOTS.write().unwrap() = Some(
        f.textures.iter().map(|(a, g, t)| (*a as usize, (*g, from_pod::<NvnTexture>(t)))).collect(),
    );
    {
        let mut idx: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        let mut large: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        let snaps = TEX_SNAPSHOTS.read().unwrap();
        for &a in &f.indexed {
            if let Some((_, t)) = snaps.as_ref().and_then(|m| m.get(&(a as usize))) {
                idx.entry(t.storage).or_default().push(a as usize);
                if texture_span(t) > SMALL_TEXTURE_SPAN {
                    large.entry(t.storage).or_default().push(a as usize);
                }
            }
        }
        *TEX_BY_STORAGE.lock().unwrap() = Some(idx);
        *TEX_LARGE_BY_STORAGE.lock().unwrap() = Some(large);
    }
    *TEX_HISTORY.lock().unwrap() = Some(SnapshotHistory {
        by_gen: f.history.iter().map(|(g, t)| (*g, from_pod::<NvnTexture>(t))).collect(),
        order: f.history.iter().map(|(g, _)| *g).collect(),
        copies: Default::default(),
    });
    TEX_GENERATION.fetch_max(f.next_gen, Relaxed);
    MAX_TEXTURE_SPAN.fetch_max(f.max_texture_span as usize, Relaxed);
    *POOL_TEXTURES.lock().unwrap() = Some(
        f.pool_textures
            .iter()
            .map(|p| {
                (
                    p.id,
                    PoolSlot {
                        obj: p.obj as usize,
                        gen: p.gen,
                        state: from_pod(&p.state),
                        view: p.view.as_ref().map(|v| from_pod(v)),
                        copy: None,
                    },
                )
            })
            .collect(),
    );
    log_pool_change(-1);
    bump_tex_table_epoch();
    for &(id, d) in &f.pool_samplers {
        register_pool_sampler(id, d);
    }
    WINDOW_ORIGIN_MODE.store(f.window_origin_mode, Relaxed);
    DEPTH_MODE.store(f.depth_mode, Relaxed);
    for (p, stages) in &f.programs {
        let list: Vec<crate::gpu::ShaderStage> =
            stages.iter().map(|&(data, control)| crate::gpu::ShaderStage { data, control }).collect();
        PROGRAM_STAGES.lock().unwrap().insert(*p as usize, stages.clone());
        crate::gpu::backend().set_program(*p as usize, &list);
    }
}

/// Every command list reachable from `roots` (through CallCommands), for a capture.
pub(crate) fn export_lists(roots: &[u64]) -> Vec<(u64, Vec<crate::capture::format::Op>)> {
    let map = COMMAND_LISTS.read().unwrap();
    let mut seen: std::collections::HashSet<u64> = Default::default();
    let mut stack: Vec<u64> = roots.to_vec();
    let mut out = Vec::new();
    while let Some(h) = stack.pop() {
        if !seen.insert(h) {
            continue;
        }
        let Some(e) = map.get(&h) else { continue };
        stack.extend_from_slice(&e.0.summary().1);
        out.push((
            h,
            e.0.ops
                .iter()
                .map(|op| crate::capture::format::Op {
                    name: op.name.to_string(),
                    typed: op.typed.clone(),
                    args: op.args.as_deref().copied(),
                })
                .collect(),
        ));
    }
    out
}

/// Installs a command list under `handle` (capture replays); it is never evicted as dead or one-shot.
pub(crate) fn insert_command_list(handle: u64, ops: Vec<crate::capture::format::Op>) {
    static NAMES: std::sync::LazyLock<StdMutex<std::collections::HashMap<String, &'static str>>> =
        std::sync::LazyLock::new(Default::default);
    let ops: Vec<RecordedNvnCommand> = ops
        .into_iter()
        .map(|op| {
            let name = *NAMES.lock().unwrap().entry(op.name.clone()).or_insert_with(|| Box::leak(op.name.into_boxed_str()));
            RecordedNvnCommand { name, typed: op.typed, args: op.args.map(Box::new) }
        })
        .collect();
    let list = std::sync::Arc::new(RecordedCommandList {
        ops,
        summary: std::sync::OnceLock::new(),
        pass_events: std::sync::OnceLock::new(),
        recorder: None,
        recorded_frame: 0,
    });
    let bytes = recorded_list_bytes(&list);
    let calls = list.summary().1.clone().into_boxed_slice();
    COMMAND_LISTS.write().unwrap().insert(handle, (list, 0, LIST_CALLED, bytes, calls));
    COMMAND_LIST_BYTES.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
    NEXT_COMMAND_HANDLE.fetch_max(handle + 1, std::sync::atomic::Ordering::Relaxed);
}

