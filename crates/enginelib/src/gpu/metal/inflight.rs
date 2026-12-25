// Command buffers in flight: committing (split by draws, time or encoders), timestamps, retiring finished ones and
// the submitted / completed serials.

use super::*;

/// A committed command buffer and what is needed to retire it: its encoders' labels/details for error reports and the
/// occlusion reports it will produce.
pub(super) struct InFlight {
    pub(super) serial: u64,
    /// The nvnQueueSubmitCommands call it belongs to (a submit may be split into several command buffers).
    pub(super) group: u64,
    pub(super) cb: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    pub(super) labels: Vec<String>,
    pub(super) details: Vec<Vec<String>>,
    pub(super) occl: Vec<(Vec<usize>, u64)>,
    /// Reports the fence watcher writes when the command buffer completes; whichever of it and `retire_oldest` comes
    /// first writes them (taken out of the Option), so the serial is never marked complete before they are in memory.
    pub(super) occl_watched: Option<std::sync::Arc<std::sync::Mutex<Option<Vec<(Vec<usize>, u64)>>>>>,
    /// TIMESTAMP reports to rewrite with GPU times (see resolve_timestamps); taken by whichever of the watcher and
    /// retire_oldest comes first.
    pub(super) ts: std::sync::Arc<std::sync::Mutex<Option<Vec<(u64, bool)>>>>,
}

/// Writes TIMESTAMP reports of a completed command buffer with the time the GPU ran them, as on the Switch: its GPU
/// start time if no GPU work precedes them in it, else its end time (nanoseconds, host clock). Until then they hold the
/// CPU time at encode. Games' dynamic resolution (a start / end pair per frame, read frames later) measures the GPU
/// through them.
pub(super) fn resolve_timestamps(serial: u64, cb: &ProtocolObject<dyn MTLCommandBuffer>, reports: &[(u64, bool)]) {
    let (start, end) = (cb.GPUStartTime(), cb.GPUEndTime());
    if !(end > 0.0 && start > 0.0) {
        return; // no GPU timing (error): the provisional CPU times stay
    }
    // On the GPU's clock without the gaps where it waited for us to encode (see note_gpu_times).
    note_gpu_times(serial, cb);
    let idle = idle_before(serial);
    let (start, end) = (start - idle, end - idle);
    static LOG: OnceLock<bool> = OnceLock::new();
    let log = *LOG.get_or_init(|| crate::settings::get().log.log_timestamps);
    for &(addr, at_start) in reports {
        let t = if at_start { start } else { end };
        let v = (t * 1e9) as u64;
        if log {
            println!(
                "[ts-gpu] f{} addr {:#x} {} t {:.3} ms",
                presented_frames(),
                addr,
                if at_start { "start" } else { "end  " },
                v as f64 / 1e6
            );
        }
        let host = crate::nvn::api::translate_virtual(addr as usize);
        let p = if fence_guard::enabled() {
            fence_guard::engine_write_ptr(host)
        } else {
            report_guard::engine_ptr(host)
        } as *mut u64;
        unsafe {
            p.write_unaligned(v);
            p.add(1).write_unaligned(v);
        }
    }
}

/// The GPU's clock as the game sees it: on the Switch the game submits faster than the GPU runs, so a span between two
/// of its timestamps is GPU work (games size their dynamic resolution by it); here the GPU idles between command
/// buffers while the next one is still being translated. Each completed command buffer, in serial order, adds the gap
/// before it to the idle left out; timestamps in it are read with the idle as of that buffer.
struct GpuClock {
    last_serial: u64,
    last_end: f64,
    idle: f64,
    /// The idle as of recent serials.
    at: std::collections::VecDeque<(u64, f64)>,
}

static GPU_CLOCK: std::sync::Mutex<GpuClock> =
    std::sync::Mutex::new(GpuClock { last_serial: 0, last_end: 0.0, idle: 0.0, at: std::collections::VecDeque::new() });

/// A command buffer completed: its GPU times join the clock (once per serial, in order: the fence watcher and the
/// retirer both see every buffer, whichever first).
pub(super) fn note_gpu_times(serial: u64, cb: &ProtocolObject<dyn MTLCommandBuffer>) {
    let (start, end) = (cb.GPUStartTime(), cb.GPUEndTime());
    if !(end > 0.0 && start > 0.0) {
        return;
    }
    let mut c = GPU_CLOCK.lock().unwrap();
    if serial <= c.last_serial {
        return;
    }
    if c.last_end > 0.0 && start > c.last_end {
        c.idle += start - c.last_end;
    }
    c.last_end = c.last_end.max(end);
    c.last_serial = serial;
    let idle = c.idle;
    c.at.push_back((serial, idle));
    // As many as can be in flight and waiting for their reports to be written.
    while c.at.len() > 64 {
        c.at.pop_front();
    }
}

fn idle_before(serial: u64) -> f64 {
    let c = GPU_CLOCK.lock().unwrap();
    c.at.iter().find(|e| e.0 == serial).map_or(c.idle, |e| e.1)
}

/// Serial of the last committed command buffer and of the last one known complete (Metal runs a queue's command buffers
/// in order, so completion of serial n implies all earlier ones). nvnQueueFenceSync records the submitted serial and
/// nvnSyncWait waits for it.
pub(super) static SUBMITTED_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(super) static COMPLETED_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn completed_serial() -> u64 {
    COMPLETED_SERIAL.load(std::sync::atomic::Ordering::Acquire)
}

pub fn submitted_serial() -> u64 {
    SUBMITTED_SERIAL.load(std::sync::atomic::Ordering::Acquire)
}

/// Command buffers allowed on the GPU at once (--frames-in-flight, default 2, 1..=4). With one, the CPU encodes the
/// next frame only after the GPU finished the previous: frame time is CPU + GPU instead of the larger of the two.
pub fn frames_in_flight() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| crate::settings::get().graphics.frames_in_flight.clamp(1, 4))
}

/// Retires the oldest in-flight command buffer: waits for it (unless `only_if_done` and it is still running), then
/// publishes its occlusion reports and GPU time and handles errors. Returns whether one was retired.
/// A command buffer the GPU discarded while recovering from an error something else caused. Metal's public error codes
/// have no such case: the driver says so only in the error's text (IOGPU's kIOGPUCommandBufferCallbackErrorInnocentVictim).
pub(super) fn innocent_victim(cb: &ProtocolObject<dyn MTLCommandBuffer>) -> bool {
    cb.error().map_or(false, |e| e.localizedDescription().to_string().contains("victim"))
}

pub(super) fn retire_oldest(g: &Gfx, only_if_done: bool) -> bool {
    // One retirer at a time (the executor and fence waits both retire): COMPLETED_SERIAL must not pass a serial whose
    // reports another thread has popped and not yet written.
    static RETIRING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // Without waiting, another thread's retire in progress counts as nothing retired here (callers poll again).
    let _retiring = if only_if_done {
        match RETIRING.try_lock() {
            Ok(l) => l,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return false,
        }
    } else {
        RETIRING.lock().unwrap_or_else(|e| e.into_inner())
    };
    let entry = {
        let mut st = g.state.lock().unwrap();
        match st.inflight.front() {
            None => return false,
            Some(e)
                if only_if_done
                    && !matches!(
                        e.cb.status(),
                        MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error
                    ) =>
            {
                return false
            }
            _ => {}
        }
        st.inflight.pop_front().unwrap()
    };
    let prev = entry.cb.clone();
    wait_or_abort(&prev, &entry.labels);
    note_gpu_times(entry.serial, &prev);
    if let Some(list) = entry.ts.lock().unwrap().take() {
        resolve_timestamps(entry.serial, &prev, &list);
    }
    if journal_on() && (!entry.occl.is_empty() || entry.occl_watched.is_some()) {
        let (s0, e0) = (prev.GPUStartTime(), prev.GPUEndTime());
        journal(|| {
            format!(
                "occl-cb {} gpu {:.3}-{:.3} retired t {:.3}",
                entry.serial,
                s0 * 1e3,
                e0 * 1e3,
                host_secs() * 1e3
            )
        });
    }
    g.state.lock().unwrap().occl.resolve(entry.occl);
    // Reports of a watched command buffer: written by the fence watcher, unless it has not got to them yet (the game's
    // fence wait must not see this serial complete before they are in memory).
    if let Some(shared) = &entry.occl_watched {
        let mut w = shared.lock().unwrap();
        if let Some(reports) = w.take() {
            let buf = g.state.lock().unwrap().occl.buf.clone();
            if let Some(buf) = buf {
                resolve_occlusion(&buf, &reports);
            }
        }
    }
    {
        // GPU busy time = union of the command buffers' GPU intervals (a frame is split into several command
        // buffers; the gaps between them are idle time, not work).
        let (start, end) = (prev.GPUStartTime(), prev.GPUEndTime());
        if end > start && end - start < 1.0 {
            static LAST_END: std::sync::Mutex<f64> = std::sync::Mutex::new(0.0);
            let mut last = LAST_END.lock().unwrap();
            let busy = end - start.max(*last);
            if busy > 0.0 {
                GPU_BUSY_US.fetch_add((busy * 1e6) as u64, std::sync::atomic::Ordering::Relaxed);
                crate::gpu::frame_breakdown::add_gpu_ns((busy * 1e9) as u64);
            }
            *last = last.max(end);
        }
        if prev.status() == MTLCommandBufferStatus::Error {
            let victim = innocent_victim(&prev);
            let mut st = g.state.lock().unwrap();
            if victim {
                // Discarded because the GPU was recovering from an error caused by something else (another process, or
                // a previous run that was just killed). Transient: skip this frame's work and carry on, but stop if it
                // keeps happening.
                st.victims_in_a_row += 1;
                println!("[!] GPU: a command buffer was discarded as an innocent victim of a GPU recovery (#{} in a row); continuing", st.victims_in_a_row);
                if st.victims_in_a_row >= 8 {
                    st.gpu_halted = true;
                    println!("[!!] GPU: rendering halted: the GPU keeps discarding work");
                }
            } else {
                let (labels, details) = (entry.labels.clone(), entry.details.clone());
                drop(st);
                report_gpu_error(&prev, &labels, &details);
                g.state.lock().unwrap().gpu_halted = true;
                println!("[!!] GPU: rendering halted to protect the system; the game keeps running without drawing");
            }
        } else {
            g.state.lock().unwrap().victims_in_a_row = 0;
        }
    }
    COMPLETED_SERIAL.fetch_max(entry.serial, std::sync::atomic::Ordering::AcqRel);
    true
}

/// Encoders per Metal command buffer before `maybe_split` commits it (--split-encoders, default 24; 0 = one
/// command buffer per submit).
/// --split-draws=N (default 600, 0 = off): end a render encoder after N draws and commit, continuing in a new encoder
/// that loads the targets. The GPU cannot start an encoder before it ends and its command buffer is committed: a
/// G-buffer pass of ~1000 draws would otherwise run entirely after it was encoded, in the GPU tail the game waits for.
/// Each cut stores and reloads every attachment, so smaller values cost GPU time (which GPU-bound scenes pay) and
/// larger ones lengthen the tail; 600 was measured as the balance on a scene of ~3000 draws.
pub(super) fn split_draws() -> u32 {
    let s = crate::settings::get();
    // Profiling: --split-draws-from=F gives every draw its own encoder from presented frame F on, so a GPU trace times
    // draws individually (each also pays a pass's load / store) without the slow-down before reaching the scene.
    if s.graphics
        .split_draws_from
        .is_some_and(|f| presented_frames() >= f)
    {
        return 1;
    }
    // --replay-ab-split=N: replay side B cuts every N draws instead (same-frame A/B of the cut's GPU cost).
    match s.replay.replay_ab_split {
        Some(b) if replay_b() => b,
        _ => s.graphics.split_draws,
    }
}

/// --split-ms=T (default 1.0, 0 = off): commit the command buffer between passes once T ms were spent encoding it.
pub(super) fn split_ms() -> f64 {
    static T: OnceLock<f64> = OnceLock::new();
    *T.get_or_init(|| crate::settings::get().graphics.split_ms)
}

pub(super) fn split_encoders() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| crate::settings::get().graphics.split_encoders)
}

/// Records a just-committed command buffer as in flight, with the encoder labels/details and occlusion reports
/// encoded into it.
pub(super) fn push_inflight(st: &mut State, cb: Retained<ProtocolObject<dyn MTLCommandBuffer>>) -> u64 {
    let serial = SUBMITTED_SERIAL.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
    rt_guard::committed(serial, &cb);
    // Occlusion reports are written as soon as the command buffer completes (on the fence watcher thread) instead of
    // when the executor later retires it: with --early-fence the game reads them before its next submit, and a
    // report still unwritten then reads as stale memory (an object that just came into range or switched LOD is culled
    // for a frame). Retiring then skips them: it runs later, and rewriting a report the
    // game reuses next frame would put the older value back over the newer one.
    let mut occl = std::mem::take(&mut st.occl.pending);
    if journal_on() && !occl.is_empty() {
        journal(|| {
            format!(
                "occl-cb {} committed with {} reports t {:.3}",
                serial,
                occl.len(),
                host_secs() * 1e3
            )
        });
    }
    let mut occl_watched = None;
    let ts_list = std::mem::take(&mut st.ts_pending);
    let ts = std::sync::Arc::new(std::sync::Mutex::new(
        (!ts_list.is_empty()).then_some(ts_list),
    ));
    struct SendBuf(Retained<ProtocolObject<dyn MTLBuffer>>);
    unsafe impl Send for SendBuf {}
    struct SendCb(Retained<ProtocolObject<dyn MTLCommandBuffer>>);
    unsafe impl Send for SendCb {}
    let occl_part = match (&st.occl.buf, occl.is_empty()) {
        (Some(buf), false) => {
            let shared = std::sync::Arc::new(std::sync::Mutex::new(Some(occl.clone())));
            occl_watched = Some(shared.clone());
            Some((SendBuf(buf.clone()), shared))
        }
        _ => None,
    };
    let has_ts = ts.lock().unwrap().is_some();
    let on_done: Option<Box<dyn FnOnce()>> = if occl_part.is_some() || has_ts {
        let ts = ts.clone();
        let cbs = SendCb(cb.clone());
        Some(Box::new(move || {
            let (occl_part, cbs) = (occl_part, cbs);
            if let Some((buf, shared)) = occl_part {
                let mut g = shared.lock().unwrap();
                if let Some(reports) = g.take() {
                    resolve_occlusion(&buf.0, &reports);
                }
            }
            if let Some(list) = ts.lock().unwrap().take() {
                resolve_timestamps(serial, &cbs.0, &list);
            }
        }))
    } else {
        // The GPU clock sees this buffer complete too (it may carry no reports of its own).
        let cbs = SendCb(cb.clone());
        Some(Box::new(move || {
            let cbs = cbs;
            note_gpu_times(serial, &cbs.0);
        }))
    };
    if fence_guard::watch(serial, &cb, on_done) {
        occl.clear();
    } else {
        occl_watched = None;
    }
    let entry = InFlight {
        serial,
        group: st.stats.submits,
        cb,
        labels: std::mem::take(&mut st.lb.enc_labels),
        details: std::mem::take(&mut st.lb.enc_details),
        occl,
        occl_watched,
        ts,
    };
    st.inflight.push_back(entry);
    serial
}

/// Submits with command buffers still in flight.
pub(super) fn groups_in_flight(st: &State) -> usize {
    match (st.inflight.front(), st.inflight.back()) {
        (Some(a), Some(b)) => (b.group - a.group + 1) as usize,
        _ => 0,
    }
}
