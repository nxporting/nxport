// NVN memory pools: the pool registry, released ranges, virtual mappings and address translation.

use super::*;

// ---------------------------------------------------------------------------
// NVN Memory Pool family.
//
// NVNmemoryPool (0x100 bytes) and NVNmemoryPoolBuilder (0x40 bytes) are
// opaque, driver-defined storage (NVN declares them as
// `char reserved[...]`) -- the game never reads their fields directly, only
// ever hands the pointer back into other nvn* calls. That means we're free
// to define our own internal layout, as long as our own Set*/Get*/Initialize
// implementations agree with each other.
#[repr(C)]
pub(crate) struct NvnMemoryPoolBuilder {
    device: usize,
    memory: usize,
    size: usize,
    flags: i32,
    _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NvnMemoryPool {
    pub memory: usize,
    pub size: usize,
    pub flags: i32,
    pub _pad: u32,
    pub device: usize,
    pub owns_memory: u8, // 1 if we host-allocated `memory` ourselves (VIRTUAL pool) and must free it on Finalize
}

impl NvnMemoryPool {
    /// NVN_MEMORY_POOL_FLAGS_CPU_NO_ACCESS: maps of the pool and of its buffers return null.
    pub(crate) fn no_cpu_access(&self) -> bool {
        self.flags & 1 != 0
    }
}

/// The pool object `pool` (non-null), read as the engine reads guest memory: through the guards' second mappings where
/// its page is held (a game can keep pool objects on a page with a render target being written back).
unsafe fn pool_object(pool: *const NvnMemoryPool) -> NvnMemoryPool {
    let mut out = std::mem::MaybeUninit::<NvnMemoryPool>::zeroed();
    let bytes = std::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u8, std::mem::size_of::<NvnMemoryPool>());
    crate::gpu::report_guard::engine_copy(bytes, pool as *const u8);
    out.assume_init()
}

// Live memory pools as (base, size) host ranges. GPU addresses are host pointers, so the Metal executor
// resolves a buffer address to its pool and wraps the pool's pages as one zero-copy MTLBuffer.
/// Pools may overlap and may start at one address: ordered by start, then the larger first, so that going backwards from
/// an address meets the innermost first.
pub(crate) type PoolKey = (usize, std::cmp::Reverse<usize>);

/// A live pool: its flags (NVN_MEMORY_POOL_FLAGS: CPU_NO_ACCESS 0x1, CPU_UNCACHED 0x2, CPU_CACHED 0x4, ...) and when it
/// was initialized, in next_order's order.
#[derive(Clone, Copy)]
pub(crate) struct Pool {
    pub(crate) flags: i32,
    pub(crate) order: u64,
}

pub(crate) static MEMORY_POOLS: std::sync::Mutex<std::collections::BTreeMap<PoolKey, Pool>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// NVNmemoryPool object -> its registration in MEMORY_POOLS. Two objects may hold the same range.
static POOL_OBJECTS: std::sync::Mutex<std::collections::BTreeMap<usize, PoolKey>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Pool object `pool` holds no range any more: its registration goes unless another object has the same.
fn forget_pool(pool: usize) {
    let mut objects = POOL_OBJECTS.lock().unwrap();
    if let Some(key) = objects.remove(&pool) {
        if !objects.values().any(|k| *k == key) {
            MEMORY_POOLS.lock().unwrap().remove(&key);
        }
    }
}

/// Bumped whenever MEMORY_POOLS or VIRTUAL_MAPS change; invalidates the per-thread lookup caches
/// below (the executor resolves pools for every buffer and texture binding: a linear scan per lookup is too slow).
pub(crate) static POOLS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn bump_pools_gen() {
    POOLS_GEN.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// Changes whenever a pool is registered or finalized, a virtual mapping changes, or guest memory is released or
/// unmapped: lookups derived from pools (gfx zero-copy buffer wrappers) are valid while it is unchanged.
pub fn pools_gen() -> u64 {
    POOLS_GEN.load(std::sync::atomic::Ordering::Acquire)
}

thread_local! {
    static POOL_CACHE: std::cell::RefCell<PoolCache> = const { std::cell::RefCell::new(PoolCache { gen: 0, entries: [(0, 0, false); 8], next: 0 }) };
}

/// Per-thread cache of recently found pools: (base, size, cpu_writable); valid while the generation matches.
pub(crate) struct PoolCache {
    pub(crate) gen: u64,
    pub(crate) entries: [(usize, usize, bool); 8],
    pub(crate) next: usize,
}

/// (base, size, cpu_writable) of the pool containing `addr` (no virtual translation).
pub(crate) fn pool_info(addr: usize) -> Option<(usize, usize, bool)> {
    let gen = POOLS_GEN.load(std::sync::atomic::Ordering::Acquire);
    let hit = POOL_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.gen != gen {
            c.gen = gen;
            c.entries = [(0, 0, false); 8];
            return None;
        }
        c.entries
            .iter()
            .copied()
            .find(|&(b, s, _)| s != 0 && addr >= b && addr < b + s)
    });
    if hit.is_some() {
        return hit;
    }
    // Ordered by base: the closest pool starting at or below `addr` that still covers it. Pools can nest (Kirby makes
    // small shader pools inside the storage of a 1.4 GB pool that also holds vertex data), so the nearest one below
    // may end before `addr`.
    let ((base, size), pool) = innermost_pool(addr, 1)?;
    let writable = pool.flags & 0x6 != 0;
    POOL_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.gen == gen {
            let i = c.next;
            c.entries[i] = (base, size, writable);
            c.next = (i + 1) % 8;
        }
    });
    Some((base, size, writable))
}

/// One order for pool initializations and the backend's GPU writes (next_order): memory a pool was initialized over
/// after a texture's last GPU write is not that texture's any more.
static ORDER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The next position in that order.
pub fn next_order() -> u64 {
    ORDER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// Whether the memory pool containing `addr` is COMPRESSIBLE (it may hold compressible textures).
pub fn memory_pool_compressible(addr: usize) -> bool {
    innermost_pool(translate_virtual(addr), 1).is_some_and(|(_, p)| p.flags & 0x80 != 0)
}

/// When the live pool containing `addr` was initialized, in next_order's order.
pub fn pool_init_order(addr: usize) -> Option<u64> {
    innermost_pool(translate_virtual(addr), 1).map(|(_, p)| p.order)
}

/// Whether the CPU can write the memory pool containing `addr` (so data the GPU reads from it may change under it).
pub fn memory_pool_cpu_writable(addr: usize) -> bool {
    pool_info(translate_virtual(addr)).map_or(false, |p| p.2)
}

/// Guest memory ranges released since the executor last looked (pool finalized / address region freed): zero-copy
/// Metal buffers wrapping them must not be reused.
pub(crate) static RELEASED_RANGES: StdMutex<Vec<(usize, usize)>> = StdMutex::new(Vec::new());

/// Address regions whose unmap is deferred until the GPU can no longer be using them: (addr, size, frame freed).
pub(crate) static PENDING_UNMAPS: StdMutex<Vec<(usize, usize, u64)>> = StdMutex::new(Vec::new());

pub(crate) fn guest_memory_released(addr: usize, size: usize) {
    unsafe { crate::guest::dirty_track::release(addr, size) };
    #[cfg(nx_native)]
    crate::gpu::metal::rt_guard::released(addr, size);
    #[cfg(nx_native)]
    crate::gpu::metal::fence_guard::released(addr, size);
    RELEASED_RANGES.lock().unwrap().push((addr, size));
    TEX_RELEASED.lock().unwrap().push((addr, size));
    bump_pools_gen();
}

/// Released ranges for the texture caches (metal::sweep_shared_storage, vulkan Textures::sweep), separate from the buffer
/// cache's list.
pub(crate) static TEX_RELEASED: StdMutex<Vec<(usize, usize)>> = StdMutex::new(Vec::new());

/// Ranges released since the texture cache last looked.
pub fn take_tex_released() -> Vec<(usize, usize)> {
    std::mem::take(&mut *TEX_RELEASED.lock().unwrap())
}

/// Ranges whose pages were replaced (deferred unmap) since the executor last looked.
pub(crate) static UNMAPPED_RANGES: StdMutex<Vec<(usize, usize)>> = StdMutex::new(Vec::new());

/// Ranges released since the last call (for the executor's buffer cache): (addr, size, pages replaced now).
pub fn take_released_ranges() -> Vec<(usize, usize, bool)> {
    let mut v: Vec<(usize, usize, bool)> = std::mem::take(&mut *RELEASED_RANGES.lock().unwrap())
        .into_iter()
        .map(|(a, s)| (a, s, false))
        .collect();
    v.extend(
        std::mem::take(&mut *UNMAPPED_RANGES.lock().unwrap())
            .into_iter()
            .map(|(a, s)| (a, s, true)),
    );
    v
}

/// Unmaps address regions freed at least `frames` presents ago (called by the executor at present).
pub fn flush_pending_unmaps(now: u64, frames: u64) {
    let mut pending = PENDING_UNMAPS.lock().unwrap();
    pending.retain(|&(addr, size, at)| {
        if now >= at + frames {
            unsafe { release_address_region(addr, size) };
            // The pages are replaced only now, and a zero-copy Metal buffer keeps the pages it was made over: the GPU
            // would read the old contents through it forever (checked with a standalone test). Draws encoded since the
            // free (recorded before it) can have wrapped this range again, and such a buffer would serve the region's
            // next allocation stale data (geometry streaks that accumulate as the game streams). Report it again;
            // this runs on the executor thread, before any later wrap.
            UNMAPPED_RANGES.lock().unwrap().push((addr, size));
            bump_pools_gen();
            false
        } else {
            true
        }
    });
}

/// The registered pool range containing `addr`, if any.
pub fn find_memory_pool(addr: usize) -> Option<(usize, usize)> {
    pool_info(addr).map(|(b, s, _)| (b, s))
}

/// Pool lifecycle ring for the crash report: each pool initialize / finalize as its memory range, an op tag, the
/// guest return address and a sequence number for recency. The report surfaces the most recent entry covering the fault
/// address, to show a pool released or recreated at that memory just before the fault. Signal-safe to read: BASE is
/// stored last, so a reader sees an entry only once its range is complete.
const POOL_LOG: usize = 128;
const POOL_INIT: u8 = 1;
const POOL_FINI: u8 = 2;
static POOL_LOG_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static POOL_LOG_BASE: [std::sync::atomic::AtomicUsize; POOL_LOG] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; POOL_LOG];
static POOL_LOG_END: [std::sync::atomic::AtomicUsize; POOL_LOG] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; POOL_LOG];
static POOL_LOG_LR: [std::sync::atomic::AtomicUsize; POOL_LOG] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; POOL_LOG];
static POOL_LOG_OP: [std::sync::atomic::AtomicU8; POOL_LOG] =
    [const { std::sync::atomic::AtomicU8::new(0) }; POOL_LOG];
static POOL_LOG_AT: [std::sync::atomic::AtomicU64; POOL_LOG] =
    [const { std::sync::atomic::AtomicU64::new(0) }; POOL_LOG];

fn record_pool(base: usize, size: usize, op: u8, lr: usize) {
    use std::sync::atomic::Ordering;
    let seq = POOL_LOG_SEQ.fetch_add(1, Ordering::Relaxed);
    let k = (seq as usize) % POOL_LOG;
    POOL_LOG_BASE[k].store(0, Ordering::Release);
    POOL_LOG_END[k].store(base + size, Ordering::Release);
    POOL_LOG_LR[k].store(lr, Ordering::Release);
    POOL_LOG_OP[k].store(op, Ordering::Release);
    POOL_LOG_AT[k].store(seq, Ordering::Release);
    POOL_LOG_BASE[k].store(base, Ordering::Release);
}

/// The most recent pool initialize / finalize whose memory range covered `addr` (signal-safe; atomics only).
pub fn pool_lifecycle_for_crash(addr: usize) -> Option<String> {
    use std::sync::atomic::Ordering;
    let (mut at, mut base, mut end, mut op, mut lr) = (0u64, 0usize, 0usize, 0u8, 0usize);
    for k in 0..POOL_LOG {
        let b = POOL_LOG_BASE[k].load(Ordering::Acquire);
        let e = POOL_LOG_END[k].load(Ordering::Acquire);
        let a = POOL_LOG_AT[k].load(Ordering::Acquire);
        if b != 0 && addr >= b && addr < e && a > at && POOL_LOG_BASE[k].load(Ordering::Acquire) == b {
            at = a;
            base = b;
            end = e;
            op = POOL_LOG_OP[k].load(Ordering::Acquire);
            lr = POOL_LOG_LR[k].load(Ordering::Acquire);
        }
    }
    if at == 0 {
        return None;
    }
    Some(format!(
        "{} {base:#x}..{end:#x} lr {lr:#x} (seq {at})",
        match op {
            POOL_INIT => "initialized",
            POOL_FINI => "finalized",
            _ => "?",
        },
    ))
}

/// A one-line classification of `addr` against the live NVN pools, for the crash report: the nearest pool at or below
/// it (inside it, or how far past its end in the gap before the next pool). Uses try_lock so it is safe to call from a
/// signal handler -- if a thread holds the lock, it just reports nothing rather than deadlocking.
pub fn classify_for_crash(addr: usize) -> Option<String> {
    let pools = MEMORY_POOLS.try_lock().ok()?;
    let below = pools.range(..=(addr, std::cmp::Reverse(0))).next_back().map(|(k, _)| (k.0, k.1 .0));
    let above = pools.range((addr + 1, std::cmp::Reverse(usize::MAX))..).next().map(|(k, _)| k.0);
    let virt = !VIRTUAL_MAPS_EMPTY.load(std::sync::atomic::Ordering::Acquire);
    Some(match below {
        Some((b, s)) if addr < b + s => format!("inside NVN pool {b:#x}+{s:#x} (off {:#x}){}", addr - b, if virt { "; virtual maps live" } else { "" }),
        Some((b, s)) => format!(
            "{:#x} PAST the end of NVN pool {b:#x}+{s:#x} (ends {:#x}){}{}",
            addr - (b + s),
            b + s,
            above.map_or(String::new(), |a| format!(", next pool {a:#x}")),
            if virt { "; virtual maps live" } else { "" },
        ),
        None => format!("below every NVN pool{}", above.map_or(String::new(), |a| format!(" (first at {a:#x})"))),
    })
}

/// The innermost pool (by start) that covers all of `[addr, addr + len)`: its start and size.
pub fn containing_pool(addr: usize, len: usize) -> Option<(usize, usize)> {
    innermost_pool(addr, len).map(|(range, _)| range)
}

fn innermost_pool(addr: usize, len: usize) -> Option<((usize, usize), Pool)> {
    MEMORY_POOLS
        .lock()
        .unwrap()
        .range(..=(addr, std::cmp::Reverse(0)))
        .rev()
        .take(4096)
        .map(|(&(b, std::cmp::Reverse(s)), &p)| ((b, s), p))
        .find(|&((b, s), _)| addr + len.max(1) <= b + s)
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolBuilderSetDefaults(builder: *mut NvnMemoryPoolBuilder) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolBuilderSetDefaults");
    if !builder.is_null() {
        // SetDefaults keeps the device SetDevice set.
        let device = (*builder).device;
        std::ptr::write_bytes(builder, 0, 1);
        (*builder).device = device;
        (*builder).flags = 0x21; // CPU_NO_ACCESS | GPU_CACHED
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolBuilderSetDevice(
    builder: *mut NvnMemoryPoolBuilder,
    device: usize,
) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolBuilderSetDevice");
    if !builder.is_null() {
        (*builder).device = device;
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolBuilderSetStorage(
    builder: *mut NvnMemoryPoolBuilder,
    memory: usize,
    size: usize,
) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolBuilderSetStorage");
    if !builder.is_null() {
        (*builder).memory = memory;
        (*builder).size = size;
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolBuilderSetFlags(
    builder: *mut NvnMemoryPoolBuilder,
    flags: i32,
) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolBuilderSetFlags");
    if !builder.is_null() {
        (*builder).flags = flags;
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolBuilderGetDevice(
    builder: *const NvnMemoryPoolBuilder,
) -> usize {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolBuilderGetDevice");
    if builder.is_null() {
        0
    } else {
        (*builder).device
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolBuilderGetMemory(
    builder: *const NvnMemoryPoolBuilder,
) -> usize {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolBuilderGetMemory");
    if builder.is_null() {
        0
    } else {
        (*builder).memory
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolBuilderGetSize(
    builder: *const NvnMemoryPoolBuilder,
) -> usize {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolBuilderGetSize");
    if builder.is_null() {
        0
    } else {
        (*builder).size
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolBuilderGetFlags(
    builder: *const NvnMemoryPoolBuilder,
) -> i32 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolBuilderGetFlags");
    if builder.is_null() {
        0
    } else {
        (*builder).flags
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolInitialize(
    pool: *mut NvnMemoryPool,
    builder: *const NvnMemoryPoolBuilder,
) -> u8 {
    crate::nvn::coverage::enter();
    let lr = crate::guest_reg!(x30);
    let fp = crate::guest_reg!(x29);
    record_hle_call("hle_nvnMemoryPoolInitialize");
    if pool.is_null() || builder.is_null() {
        return 0; // NVN_FALSE
    }
    let size = (*builder).size;
    if size == 0 {
        return 0;
    }
    let mut memory = (*builder).memory;
    let mut owns_memory = 0u8;
    if memory == 0 {
        // A pool given no storage (VIRTUAL pools) gets memory of its own.
        let Some(out) = crate::horizon::os::memory::engine_region(size) else { return 0 };
        memory = out;
        owns_memory = 1;
    }
    std::ptr::write(
        pool,
        NvnMemoryPool {
            memory,
            size,
            flags: (*builder).flags,
            _pad: 0,
            device: (*builder).device,
            owns_memory,
        },
    );
    {
        // Pools live until nvnMemoryPoolFinalize and may overlap: Kirby creates small shader pools inside the storage of
        // a live 1.4 GB pool that also holds vertex data (lookups take the innermost covering pool). Only a pool object
        // initialized again without Finalize replaces its own earlier registration.
        forget_pool(pool as usize);
        let key = (memory, std::cmp::Reverse(size));
        POOL_OBJECTS.lock().unwrap().insert(pool as usize, key);
        MEMORY_POOLS.lock().unwrap().insert(key, Pool { flags: (*builder).flags as i32, order: next_order() });
        bump_pools_gen();
    }
    record_pool(memory, size, POOL_INIT, lr);
    println!(
        "[+] NVN: MemoryPool initialized: memory={:#x} size={} flags={:#x} (host-allocated={})",
        memory,
        size,
        (*builder).flags,
        owns_memory != 0
    );
    if size >= 64 << 20 {
        // Big pools (render targets, streaming): who sizes them (mods such as UltraCam enlarge some).
        let base = crate::guest::loader::main_base();
        let chain = [format!("main+{:#x}", lr.wrapping_sub(base)), crate::guest::frames::chain_text(fp, 10)];
        println!(
            "[+] NVN:   pool of {} MB created from {}",
            size >> 20,
            chain.join(" <- ")
        );
    }
    1 // NVN_TRUE
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolFinalize(pool: *mut NvnMemoryPool) {
    crate::nvn::coverage::enter();
    let lr = crate::guest_reg!(x30);
    record_hle_call("hle_nvnMemoryPoolFinalize");
    if pool.is_null() {
        return;
    }
    let base = (*pool).memory;
    record_pool(base, (*pool).size, POOL_FINI, lr);
    println!("[+] NVN: MemoryPool finalized: memory={:#x} size={}", base, (*pool).size);
    guest_memory_released(base, (*pool).size);
    super::command_buffer::command_memory_ended(pool as usize);
    forget_pool(pool as usize);
    // A virtual pool's mappings go with it: its address range may be handed out again.
    if !VIRTUAL_MAPS_EMPTY.load(std::sync::atomic::Ordering::Acquire) {
        let end = base + (*pool).size;
        let mut maps = VIRTUAL_MAPS.lock().unwrap();
        maps.retain(|&(v, s, _)| v + s <= base || v >= end);
        VIRTUAL_MAPS_EMPTY.store(maps.is_empty(), std::sync::atomic::Ordering::Release);
    }
    bump_pools_gen();
    if (*pool).owns_memory != 0 && (*pool).memory != 0 {
        crate::horizon::os::memory::release_address_region(
            (*pool).memory,
            (*pool).size.next_multiple_of(crate::horizon::os::memory::REGION_ALIGN),
        );
    }
    std::ptr::write_bytes(pool, 0, 1);
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolMap(pool: *const NvnMemoryPool) -> usize {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolMap");
    if pool.is_null() {
        return 0;
    }
    let pool = pool_object(pool);
    if pool.no_cpu_access() { 0 } else { pool.memory }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolGetBufferAddress(pool: *const NvnMemoryPool) -> u64 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolGetBufferAddress");
    // No separate GPU virtual address space exists here -- the host pointer
    // *is* the "GPU address" by our own internal convention, consistent with
    // how our NVN implementation resolves texture/buffer storage elsewhere.
    if pool.is_null() {
        0
    } else {
        pool_object(pool).memory as u64
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolSetDebugLabel(
    _pool: *mut NvnMemoryPool,
    _label: *const c_char,
) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolSetDebugLabel");
    // Debug-only on real hardware too; no functional effect.
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolGetFlags(pool: *const NvnMemoryPool) -> i32 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolGetFlags");
    if pool.is_null() {
        0
    } else {
        pool_object(pool).flags
    }
}

/// NVNmappingRequest: maps `size` bytes of a VIRTUAL pool (at `virtual_offset`) onto PHYSICAL pool storage.
#[repr(C)]
pub struct NvnMappingRequest {
    pub physical_pool: *const NvnMemoryPool,
    pub physical_offset: i64,
    pub virtual_offset: i64,
    pub size: u64,
    pub storage_class: i32,
}

/// Virtual pool pages mapped onto physical pool memory, as (virtual start, size, physical start). Physical pool memory
/// is only 4 KB aligned, so the host pages cannot be remapped (16 KB pages); addresses are translated instead.
pub(crate) static VIRTUAL_MAPS: StdMutex<Vec<(usize, usize, usize)>> = StdMutex::new(Vec::new());

/// No virtual mappings exist (translate_virtual can skip the lock).
pub(crate) static VIRTUAL_MAPS_EMPTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The host address backing `addr`: inside a mapped range of a VIRTUAL pool, the physical memory it maps to.
pub fn translate_virtual(addr: usize) -> usize {
    if VIRTUAL_MAPS_EMPTY.load(std::sync::atomic::Ordering::Acquire) {
        return addr;
    }
    // Each thread keeps a copy of the mappings sorted by start, refreshed when the pool generation changes (every
    // mapping change bumps it): this runs several times per draw binding on the encoding threads, too often for the
    // global lock and a linear scan. Mappings never overlap (a new one splits what was there), so a binary search finds
    // the one mapping.
    thread_local! {
        static MAPS: std::cell::RefCell<(u64, Vec<(usize, usize, usize)>)> = const { std::cell::RefCell::new((0, Vec::new())) };
    }
    let gen = pools_gen();
    MAPS.with(|m| {
        let mut m = m.borrow_mut();
        if m.0 != gen {
            let mut v = VIRTUAL_MAPS.lock().unwrap().clone();
            v.sort_unstable_by_key(|e| e.0);
            *m = (gen, v);
        }
        let maps = &m.1;
        let i = maps.partition_point(|&(v, _, _)| v <= addr);
        match i.checked_sub(1).map(|i| maps[i]) {
            Some((v, s, p)) if addr < v + s => p + (addr - v),
            _ => addr,
        }
    })
}

/// NVN_MEMORY_POOL_FLAGS_VIRTUAL_BIT.
const POOL_VIRTUAL: i32 = 0x200;

/// `[addr, addr + len)` lies in a virtual pool and no page of it is mapped: the GPU reads zero there and its writes go
/// nowhere.
pub fn virtual_hole(addr: usize, len: usize) -> bool {
    thread_local! {
        static HOLES: std::cell::RefCell<(u64, Vec<(usize, usize)>, Vec<(usize, usize)>)> = const { std::cell::RefCell::new((0, Vec::new(), Vec::new())) };
    }
    let gen = pools_gen();
    HOLES.with(|h| {
        let mut h = h.borrow_mut();
        if h.0 != gen {
            let pools: Vec<(usize, usize)> = MEMORY_POOLS
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, p)| p.flags & POOL_VIRTUAL != 0)
                .map(|(k, _)| (k.0, k.0 + k.1 .0))
                .collect();
            let mut maps: Vec<(usize, usize)> = VIRTUAL_MAPS.lock().unwrap().iter().map(|&(v, s, _)| (v, v + s)).collect();
            maps.sort_unstable();
            *h = (gen, pools, maps);
        }
        let end = addr + len.max(1);
        if !h.1.iter().any(|&(s, e)| addr >= s && end <= e) {
            return false;
        }
        let i = h.2.partition_point(|&(v, _)| v < end);
        !i.checked_sub(1).is_some_and(|i| h.2[i].1 > addr)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolMapVirtual(
    pool: *const NvnMemoryPool,
    num_requests: i32,
    requests: *const NvnMappingRequest,
) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolMapVirtual");
    if pool.is_null() || requests.is_null() || num_requests < 0 {
        return 0;
    }
    for i in 0..num_requests as usize {
        let r = &*requests.add(i);
        let (voff, size) = (r.virtual_offset as usize, r.size as usize);
        if voff + size > (*pool).size {
            return 0;
        }
        let vstart = (*pool).memory + voff;
        let mut maps = VIRTUAL_MAPS.lock().unwrap();
        // Split any existing mapping around the new range (a remap or an unmap replaces what was there).
        let mut kept = Vec::new();
        for &(v, s, p) in maps.iter() {
            if v + s <= vstart || v >= vstart + size {
                kept.push((v, s, p));
                continue;
            }
            if v < vstart {
                kept.push((v, vstart - v, p));
            }
            if v + s > vstart + size {
                let cut = vstart + size - v;
                kept.push((vstart + size, s - cut, p + cut));
            }
        }
        if !r.physical_pool.is_null() {
            kept.push((
                vstart,
                size,
                (*r.physical_pool).memory + r.physical_offset as usize,
            ));
        }
        *maps = kept;
        VIRTUAL_MAPS_EMPTY.store(maps.is_empty(), std::sync::atomic::Ordering::Release);
        bump_pools_gen();
        drop(maps);
        // Zero-copy buffers wrapping the old backing of this range are stale.
        guest_memory_released(vstart, size);
        println!(
            "[+] NVN: MapVirtual {:#x}+{:#x} -> {}",
            vstart,
            size,
            if r.physical_pool.is_null() {
                "unmapped".to_string()
            } else {
                format!(
                    "{:#x}",
                    (*r.physical_pool).memory + r.physical_offset as usize
                )
            }
        );
    }
    1
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolFlushMappedRange(
    _pool: *const NvnMemoryPool,
    _offset: i64,
    _size: i64,
) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolFlushMappedRange");
    // Apple Silicon is a unified-memory architecture -- there's no CPU/GPU
    // cache-coherency gap to flush across, unlike the Tegra X1's split
    // pools. A no-op is the semantically *correct* behavior here, not a gap.
    1
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolInvalidateMappedRange(
    pool: *const NvnMemoryPool,
    offset: i64,
    size: i64,
) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnMemoryPoolInvalidateMappedRange");
    if !pool.is_null() && offset >= 0 && size > 0 {
        crate::gpu::backend().invalidate_mapped_range(pool_object(pool).memory + offset as usize, size as usize);
    }
    1
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnMemoryPoolGetSize(pool: *const NvnMemoryPool) -> usize {
    crate::nvn::coverage::enter();
    if pool.is_null() {
        0
    } else {
        pool_object(pool).size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pools starting at one address: each is found where it is the innermost that covers, and one's end leaves the
    /// other's registration.
    #[test]
    fn pools_that_start_together() {
        let at = 0x6123_0000_0000usize;
        let register = |object: usize, size: usize, flags: i32| {
            let key = (at, std::cmp::Reverse(size));
            POOL_OBJECTS.lock().unwrap().insert(object, key);
            MEMORY_POOLS.lock().unwrap().insert(key, Pool { flags, order: next_order() });
            bump_pools_gen();
        };
        register(1, 0x10000, 2);
        register(2, 0x1000, 1);
        assert_eq!(containing_pool(at + 0x800, 1), Some((at, 0x1000)));
        assert_eq!(containing_pool(at + 0x800, 0x1000), Some((at, 0x10000)));
        assert!(!memory_pool_cpu_writable(at + 0x800) && memory_pool_cpu_writable(at + 0x2000));
        register(3, 0x1000, 1);
        forget_pool(2);
        assert_eq!(containing_pool(at, 1), Some((at, 0x1000)));
        forget_pool(3);
        assert_eq!(containing_pool(at, 1), Some((at, 0x10000)));
        forget_pool(1);
        assert_eq!(containing_pool(at, 1), None);
    }
}
