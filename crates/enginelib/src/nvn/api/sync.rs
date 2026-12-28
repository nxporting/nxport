// NVN syncs and events.

use super::*;

// ---------------------------------------------------------------------------
// NVN Sync & Event family. NVNsync is 0x40 (64) bytes, NVNevent is 0x40 (64) bytes.
#[repr(C)]
pub struct NvnSync {
    pub device: usize,
    /// Serial of the last command buffer submitted before the fence (0: nothing to wait for).
    pub serial: u64,
    /// A window's texture-available sync (nvnWindowAcquireTexture) signals at a time rather than at a submit: the host
    /// clock's ns (0: none).
    available_at: u64,
    /// Whether the sync has ever been fenced: until then waits on it do nothing.
    fenced: u32,
    pub _pad: [u8; 36],
}

fn available_at(sync: *mut NvnSync) -> *mut u64 {
    unsafe { &raw mut (*sync).available_at }
}

/// The sync signals once the work up to submit `serial` has completed.
pub(crate) unsafe fn fence(sync: *mut NvnSync, serial: u64) {
    (*sync).available_at = 0;
    (*sync).serial = serial;
    (*sync).fenced = 1;
}

/// Whether the sync has been fenced since it was initialized.
pub(crate) unsafe fn is_fenced(sync: *const NvnSync) -> bool {
    !sync.is_null() && (*sync).fenced != 0
}

/// The sync signals `after` from now (the window's texture becomes available then).
pub(crate) unsafe fn set_available_at(sync: *mut NvnSync, after: std::time::Duration) {
    (*sync).serial = 0;
    (*sync).fenced = 1;
    let at = if after.is_zero() { 0 } else { crate::platform::clock::now_ns() + after.as_nanos() as u64 };
    std::ptr::write_unaligned(available_at(sync), at);
    if at != 0 {
        *LAST_AVAILABLE.lock().unwrap() = (sync as usize, at);
    }
}

/// The texture-available sync handed out by the last acquire, and its time (host clock ns).
static LAST_AVAILABLE: std::sync::Mutex<(usize, u64)> = std::sync::Mutex::new((0, 0));

/// The game has waited on a texture-available sync on the CPU (nvnSyncWait): it paces itself that way.
static CPU_WAITS_AVAILABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Before an acquire hands out the next texture: a game that never waited on the CPU for the previous texture's
/// available time (it waits on the GPU, nvnQueueWaitSync) is held here until that time, as a console's acquire blocks
/// once every window texture is in use. The wait is time the frame had to spare. Not for games that wait on the sync
/// on the CPU: they may acquire the next texture before waiting for the last one, on a thread holding their own locks.
pub(crate) unsafe fn wait_unwaited_available() {
    if CPU_WAITS_AVAILABLE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (sync, at) = *LAST_AVAILABLE.lock().unwrap();
    if sync == 0 || at == 0 {
        return;
    }
    let s = sync as *mut NvnSync;
    if std::ptr::read_unaligned(available_at(s)) != at {
        return; // waited for (or the sync was reused)
    }
    std::ptr::write_unaligned(available_at(s), 0);
    let now = crate::platform::clock::now_ns();
    if at > now {
        crate::nvn::api::pacing_slack((at - now) as f64 / 1e9);
        crate::horizon::hle::hle_sleep_ns(at - now);
    }
}

/// nvnSyncWait on a texture-available sync: waits until its time (or the timeout). None: not such a sync.
unsafe fn available_wait(sync: *mut NvnSync, timeout_ns: u64) -> Option<i32> {
    let at = std::ptr::read_unaligned(available_at(sync));
    if at == 0 {
        return None;
    }
    CPU_WAITS_AVAILABLE.store(true, std::sync::atomic::Ordering::Relaxed);
    let now = crate::platform::clock::now_ns();
    if at <= now {
        std::ptr::write_unaligned(available_at(sync), 0);
        return Some(0);
    }
    if timeout_ns < at - now {
        // Time spent waiting is time the frame had to spare, also when the game waits in several shorter calls.
        crate::nvn::api::pacing_slack(timeout_ns as f64 / 1e9);
        crate::horizon::hle::hle_sleep_ns(timeout_ns);
        return Some(2);
    }
    crate::nvn::api::pacing_slack((at - now) as f64 / 1e9);
    crate::horizon::hle::hle_sleep_ns(at - now);
    std::ptr::write_unaligned(available_at(sync), 0);
    #[cfg(nx_native)]
    crate::gpu::metal::frame_started();
    Some(1)
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnSyncInitialize(sync: *mut NvnSync, device: usize) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnSyncInitialize");
    if sync.is_null() {
        return 0;
    }
    std::ptr::write_bytes(sync, 0, 1);
    (*sync).device = device;
    1
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnSyncFinalize(sync: *mut NvnSync) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnSyncFinalize");
    if !sync.is_null() {
        std::ptr::write_bytes(sync, 0, 1);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnSyncSetDebugLabel(_sync: *mut NvnSync, _label: *const c_char) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnSyncSetDebugLabel");
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnSyncWait(sync: *const NvnSync, timeout_ns: u64) -> i32 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnSyncWait");
    crate::gpu::frame_breakdown::sample_main_cpu();
    let pacing = !sync.is_null() && std::ptr::read_unaligned(available_at(sync as *mut NvnSync)) != 0;
    let _w = crate::gpu::frame_breakdown::wait(if pacing {
        crate::gpu::frame_breakdown::Wait::Pacing
    } else {
        crate::gpu::frame_breakdown::Wait::Fence
    });
    if !sync.is_null() {
        match available_wait(sync as *mut NvnSync, timeout_ns) {
            Some(r) => return r,
            None => {}
        }
    }
    // NVN_SYNC_WAIT_RESULT: ALREADY_SIGNALED 0, CONDITION_SATISFIED 1, TIMEOUT_EXPIRED 2, FAILED 3.
    if !is_fenced(sync) {
        return 3;
    }
    let serial = (*sync).serial;
    let gpu = crate::gpu::backend();
    crate::capture::record::hold(serial);
    if serial == 0 || gpu.wait_fence(serial, 0) {
        return 0;
    }
    let t0 = std::time::Instant::now();
    let r = if gpu.wait_fence(serial, timeout_ns) {
        1
    } else {
        2
    };
    if log_timestamps() {
        let now = crate::platform::clock::now_ms();
        println!(
            "[ts] syncwait for submit {} (latest {}) {:.1} ms, ended t {:.3} ms thread {:?}",
            serial,
            gpu.submitted_serial(),
            t0.elapsed().as_secs_f64() * 1e3,
            now,
            std::thread::current().name()
        );
    }
    // Debug: --log-sync prints every 20th blocking wait: which submit it waited for, relative to the latest.
    static LOG: OnceLock<bool> = OnceLock::new();
    if *LOG.get_or_init(|| crate::settings::get().log.log_sync) {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 20 == 0 {
            let fp = crate::guest_reg!(x29);
            println!("[sync] wait for submit {} (latest {}) took {:.1} ms timeout {} thread {:?} callers {}", serial, gpu.submitted_serial(),
                t0.elapsed().as_secs_f64() * 1e3, timeout_ns, std::thread::current().name(), guest_chain(fp));
        }
    }
    r
}

/// NVNeventBuilder (32 bytes): the memory pool and offset of the event's 32-bit value.
#[repr(C)]
pub struct NvnEventBuilder {
    pub pool: usize,
    pub offset: i64,
    pub _pad: [u8; 16],
}

/// NVNevent (64 bytes). Its value is a u32 in the memory pool at `offset`; `addr` is that address (the pool's memory,
/// which is also its GPU address here).
#[repr(C)]
pub struct NvnEvent {
    pub pool: usize,
    pub offset: i64,
    pub addr: usize,
    pub _pad: [u8; 40],
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventBuilderSetDefaults(b: *mut NvnEventBuilder) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnEventBuilderSetDefaults");
    if !b.is_null() {
        std::ptr::write_bytes(b, 0, 1);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventBuilderSetStorage(b: *mut NvnEventBuilder, pool: usize, offset: i64) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnEventBuilderSetStorage");
    if !b.is_null() {
        (*b).pool = pool;
        (*b).offset = offset;
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventBuilderGetStorage(b: *const NvnEventBuilder, offset: *mut i64) -> usize {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnEventBuilderGetStorage");
    if b.is_null() {
        return 0;
    }
    if !offset.is_null() {
        *offset = (*b).offset;
    }
    (*b).pool
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventBuilderGetMemoryPool(b: *const NvnEventBuilder) -> usize {
    crate::nvn::coverage::enter();
    if b.is_null() { 0 } else { (*b).pool }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventBuilderGetMemoryOffset(b: *const NvnEventBuilder) -> i64 {
    crate::nvn::coverage::enter();
    if b.is_null() { 0 } else { (*b).offset }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventInitialize(event: *mut NvnEvent, builder: *const NvnEventBuilder) -> u8 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnEventInitialize");
    if event.is_null() || builder.is_null() {
        return 0;
    }
    let (pool, offset) = ((*builder).pool, (*builder).offset);
    let memory = if pool == 0 { 0 } else { (*(pool as *const NvnMemoryPool)).memory };
    if memory == 0 {
        return 0;
    }
    std::ptr::write(event, NvnEvent { pool, offset, addr: (memory as i64 + offset) as usize, _pad: [0; 40] });
    1
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventFinalize(event: *mut NvnEvent) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnEventFinalize");
    if !event.is_null() {
        std::ptr::write_bytes(event, 0, 1);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventGetValue(event: *const NvnEvent) -> u32 {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnEventGetValue");
    if event.is_null() || (*event).addr == 0 {
        return 0;
    }
    event_value((*event).addr as u64)
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventSignal(event: *mut NvnEvent, mode: i32, value: u32) {
    crate::nvn::coverage::enter();
    record_hle_call("hle_nvnEventSignal");
    if !event.is_null() && (*event).addr != 0 {
        event_signal((*event).addr as u64, mode, value);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventGetMemoryPool(event: *const NvnEvent) -> usize {
    crate::nvn::coverage::enter();
    if event.is_null() { 0 } else { (*event).pool }
}

#[no_mangle]
pub unsafe extern "C" fn hle_nvnEventGetMemoryOffset(event: *const NvnEvent) -> i64 {
    crate::nvn::coverage::enter();
    if event.is_null() { 0 } else { (*event).offset }
}

/// The value of the event whose u32 lives at `addr`.
pub(crate) unsafe fn event_value(addr: u64) -> u32 {
    let a = crate::gpu::report_guard::engine_ptr(crate::nvn::api::translate_virtual(addr as usize)) as *const u32;
    (*(a as *const std::sync::atomic::AtomicU32)).load(std::sync::atomic::Ordering::Acquire)
}

/// nvnEventSignal: a CPU write of the event's value (waits for GPU work reading the page, marks it written).
pub(crate) unsafe fn event_signal(addr: u64, mode: i32, value: u32) {
    let a = crate::nvn::api::translate_virtual(addr as usize);
    crate::guest::dirty_track::before_host_write(a, 4);
    event_apply(crate::gpu::report_guard::engine_ptr(a) as *const u32, mode, value);
}

/// Applies a signal to the event value at `p`: NVNeventSignalMode WRITE (0) stores `value`, ADD (1) adds it atomically.
pub(crate) unsafe fn event_apply(p: *const u32, mode: i32, value: u32) {
    let v = &*(p as *const std::sync::atomic::AtomicU32);
    if mode == 1 {
        v.fetch_add(value, std::sync::atomic::Ordering::AcqRel);
    } else {
        v.store(value, std::sync::atomic::Ordering::Release);
    }
}

/// Whether a wait for `value` passes: NVNeventWaitMode EQUAL (0), or GEQUAL_WRAP (1: memory - value < 0x80000000).
pub(crate) unsafe fn event_passes(addr: u64, mode: i32, value: u32) -> bool {
    let m = event_value(addr);
    if mode == 1 { m.wrapping_sub(value) < 0x8000_0000 } else { m == value }
}

/// nvnCommandBufferWaitEvent as the queue reaches it: the GPU waits until the event passes. Commands earlier in the
/// stream have signalled it already; a signal still to come must come from the CPU (nvnEventSignal), which this waits
/// for. NVN calls a wait that never passes a GPU timeout; it gives up after 2 s with a log line.
pub(crate) unsafe fn event_wait(addr: u64, mode: i32, value: u32) {
    let start = std::time::Instant::now();
    while !event_passes(addr, mode, value) {
        if start.elapsed() > std::time::Duration::from_secs(2) {
            println!(
                "[!] NVN: WaitEvent on {addr:#x} (mode {mode}, value {value:#x}) never passed (value {:#x}): a GPU timeout on the console",
                event_value(addr)
            );
            return;
        }
        std::thread::sleep(std::time::Duration::from_micros(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sync_is_fenced_until_initialized_again() {
        unsafe {
            let mut s: NvnSync = std::mem::zeroed();
            let p = &raw mut s;
            hle_nvnSyncInitialize(p, 1);
            assert!(!is_fenced(p));
            fence(p, 0);
            assert!(is_fenced(p));
            hle_nvnSyncInitialize(p, 1);
            assert!(!is_fenced(p));
            set_available_at(p, std::time::Duration::from_secs(5));
            fence(p, 7);
            assert_eq!((s.serial, s.available_at), (7, 0));
        }
    }
}
