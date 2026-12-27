// --capture-frame=N: writes presented frame N as a capture (format.rs) when the game presents it.
//
// The frame is captured as it stands after its last submit: the game's thread that waits for the frame's fence is
// held until the capture is written (as --replay holds it), the GPU is drained, and guest memory then holds what the
// frame's commands read, the CPU's writes for this frame and the GPU's results alike. Replaying from there reproduces
// the frame (--replay re-runs frames from the same point). Inline uniform updates are the exception: memory has the
// last update, so a draw that read a range before the frame updated it reads the newer data in a replay.
// Textures only the GPU holds are read at the frame's first submit instead, before its work runs: a frame reads them
// before re-rendering them (blending into them, sampling their previous contents), and their state at the end would
// start the replay from what the frame itself produced.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use super::format::{self, Frame, GpuTexture, MemoryWriter, SeqWriter, PAGE};
use crate::nvn::cmd::Cmd;

static SUBMITS: Mutex<Vec<Vec<u64>>> = Mutex::new(Vec::new());
/// The GPU-only textures as the captured frame found them (read at its first submit), and how many could not be read.
static START_TEXTURES: Mutex<Option<(Vec<crate::gpu::GpuOnlyTexture>, usize)>> = Mutex::new(None);
/// Set from the frame's first submit until its capture is written: fence waits for its work are held.
static CAPTURING: AtomicBool = AtomicBool::new(false);
/// Fence serials above this belong to the captured frame's last submit. Waits for its earlier submits pass: the game may
/// need their results to make the next one (Kirby and the Forgotten Land).
static HOLD_ABOVE: AtomicU64 = AtomicU64::new(u64::MAX);
/// Submits of the frame being made, and of the frame before it: which submit is a frame's last one.
static FRAME_SUBMITS: AtomicUsize = AtomicUsize::new(0);
static LAST_FRAME_SUBMITS: AtomicUsize = AtomicUsize::new(0);
/// The thread that submits (and presents): never held.
static SUBMITTER: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);

fn target() -> Option<u64> {
    crate::settings::get().replay.capture_frame
}

/// Presented frame n is captured: --capture-frame, or within --capture-frame..=--capture-last.
fn wanted(n: u64) -> bool {
    let r = &crate::settings::get().replay;
    r.capture_frame.is_some_and(|f| n == f || r.capture_last.is_some_and(|l| (f..=l).contains(&n)))
}

/// nvnQueueSubmitCommands, before the backend runs the lists.
pub(crate) fn on_submit(handles: &[u64]) {
    if target().is_none() {
        return;
    }
    let gpu = crate::gpu::backend();
    let nth = FRAME_SUBMITS.fetch_add(1, Ordering::AcqRel) + 1;
    if !wanted(gpu.presented_frames() + 1) {
        return;
    }
    let mut s = SUBMITS.lock().unwrap();
    if s.is_empty() {
        let mut start = Vec::new();
        let skipped = gpu.gpu_only_textures(&mut |t| start.push(t));
        *START_TEXTURES.lock().unwrap() = Some((start, skipped));
        HOLD_ABOVE.store(u64::MAX, Ordering::Release);
        *SUBMITTER.lock().unwrap() = Some(std::thread::current().id());
        CAPTURING.store(true, Ordering::Release);
    }
    if nth == LAST_FRAME_SUBMITS.load(Ordering::Acquire) {
        HOLD_ABOVE.store(gpu.submitted_serial(), Ordering::Release);
    }
    s.push(handles.to_vec());
}

/// nvnSyncWait: a wait for the captured frame's last submit returns once the capture is written, so the game does not move on
/// and change the memory being captured.
pub(crate) fn hold(serial: u64) {
    if !CAPTURING.load(Ordering::Acquire) || serial <= HOLD_ABOVE.load(Ordering::Acquire) {
        return;
    }
    if *SUBMITTER.lock().unwrap() == Some(std::thread::current().id()) {
        return;
    }
    while CAPTURING.load(Ordering::Acquire) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// nvnQueuePresentTexture, before the backend presents.
pub(crate) fn on_present(texture: usize, crop: [i32; 4]) {
    if target().is_none() {
        return;
    }
    let n = crate::gpu::backend().presented_frames() + 1;
    LAST_FRAME_SUBMITS.store(FRAME_SUBMITS.swap(0, Ordering::AcqRel), Ordering::Release);
    if !wanted(n) {
        return;
    }
    let ranged = crate::settings::get().replay.capture_last.is_some();
    let submits = std::mem::take(&mut *SUBMITS.lock().unwrap());
    let dir = crate::settings::get()
        .replay
        .capture_dir
        .clone()
        .map(|d| if ranged { d.join(format!("frame_{n}")) } else { d })
        .or_else(|| crate::profile::data_subdir("captures").map(|d| d.join(format!("frame_{n}"))))
        .unwrap_or_else(|| PathBuf::from(format!("capture_frame_{n}")));
    let t0 = std::time::Instant::now();
    match write_capture(&dir, n, &submits, texture, crop, &[]) {
        Ok(summary) => println!(
            "[capture] frame {} written to {} in {:.1} s: {}",
            n,
            dir.display(),
            t0.elapsed().as_secs_f64(),
            summary
        ),
        Err(e) => eprintln!("[capture] frame {n}: {e}"),
    }
    CAPTURING.store(false, Ordering::Release);
    let last = crate::settings::get().replay.capture_last.unwrap_or(n);
    if crate::settings::get().replay.capture_exit && n >= last {
        std::process::exit(0);
    }
}

/// Guest memory a command reads or writes, beyond what textures and pools cover: (address, length).
fn cmd_ranges(c: &Cmd, out: &mut Vec<(u64, u64)>) {
    // Native commands: what their NVN equivalents name (units' lists are captured with the lists).
    if let Cmd::ModelDraw(m) = c {
        for item in &m.items {
            if let Some(c) = item.cmd() {
                cmd_ranges(&c, out);
            }
        }
        return;
    }
    let mut add = |a: u64, len: u64| {
        if a > 0x10000 && len > 0 {
            let a = crate::nvn::api::translate_virtual(a as usize) as u64;
            out.push((a, a + len));
        }
    };
    match c {
        Cmd::BindVertexBuffer { addr, size, .. }
        | Cmd::BindUniformBuffer { addr, size, .. }
        | Cmd::BindStorageBuffer { addr, size, .. } => add(*addr, *size as u64),
        Cmd::UpdateUniformBuffer { addr, offset, data } => {
            add((*addr as i64 + *offset as i64) as u64, data.len() as u64)
        }
        Cmd::DrawElements { index_addr, count, .. } | Cmd::DrawElementsInstanced { index_addr, count, .. } => {
            add(*index_addr, *count as u64 * 4)
        }
        Cmd::DrawArraysIndirect { addr, .. } => add(*addr, 16),
        Cmd::DrawElementsIndirect { index_addr, addr, .. } => {
            add(*addr, 20);
            add(*index_addr, 4);
        }
        Cmd::MultiDrawIndirectCount(m) => {
            add(m.addr, m.max.max(0) as u64 * m.stride.max(16) as u64);
            add(m.count_addr, 4);
            if let Some((_, a)) = m.index {
                add(a, 4);
            }
        }
        Cmd::DispatchComputeIndirect { addr } => add(*addr, 12),
        Cmd::ReportCounter { addr, .. } | Cmd::ReportValue { addr, .. } => add(*addr, 16),
        Cmd::SetRenderEnableConditional { counters, .. } => add(*counters, 24),
        Cmd::BindTexturesDeferred { handles, count, .. } => add(*handles, *count as u64 * 8),
        Cmd::BindDeferred { kind, stage, first, count, array } => {
            add(*array, (*count).clamp(0, 32) as u64 * kind.element_size());
            for b in unsafe { crate::nvn::cmd::deferred_binds(*kind, *stage, *first, *count, *array) } {
                if let Cmd::BindUniformBuffer { addr, size, .. } | Cmd::BindStorageBuffer { addr, size, .. } = b {
                    add(addr, size as u64);
                }
            }
        }
        Cmd::CopyBufferToBuffer { src, dst, size } => {
            add(*src, *size as u64);
            add(*dst, *size as u64);
        }
        Cmd::ClearBuffer { dst, size, .. } => add(*dst, *size as u64),
        Cmd::SignalEvent { addr, .. } | Cmd::WaitEvent { addr, .. } => add(*addr, 4),
        _ => {}
    }
}

/// Writes a capture of the submits `submits` (presenting `present`) to `dir`: the frontend state, the lists, the memory
/// of every pool and whatever the commands name outside them, `extra` ranges too, and the backend's GPU-only textures.
pub(crate) fn write_capture(
    dir: &Path,
    n: u64,
    submits: &[Vec<u64>],
    present: usize,
    crop: [i32; 4],
    extra: &[(u64, u64)],
) -> Result<String, String> {
    let gpu = crate::gpu::backend();
    gpu.wait_serial(gpu.submitted_serial(), u64::MAX);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let roots: Vec<u64> = submits.iter().flatten().copied().collect();
    let lists = crate::nvn::api::export_lists(&roots);
    let frontend = crate::nvn::api::export_frontend();

    // Memory: every pool, program control sections, and whatever commands name outside them.
    let mut ranges: Vec<(u64, u64)> = frontend.pools.iter().map(|&(b, s, _)| (b, b + s)).collect();
    ranges.extend_from_slice(extra);
    for (_, stages) in &frontend.programs {
        for &(_, control) in stages {
            if control > 0x10000 {
                let len = unsafe { (*((control + 0x20) as *const u32) as u64).clamp(0x400, 0x4000) };
                ranges.push((control, control + len));
            }
        }
    }
    let mut named = Vec::new();
    for (_, ops) in &lists {
        for op in ops {
            if let Some(c) = &op.typed {
                cmd_ranges(c, &mut named);
            }
        }
    }
    let pooled = format::merge_ranges(ranges.clone());
    let inside = |a: u64, b: u64| {
        let i = pooled.partition_point(|r| r.0 <= a);
        i > 0 && pooled[i - 1].1 >= b
    };
    let outside: Vec<(u64, u64)> = named.into_iter().filter(|&(a, b)| !inside(a, b)).collect();
    let n_outside = outside.len();
    ranges.extend(outside);
    let ranges = format::merge_ranges(ranges);

    // The presented image, as this run rendered it.
    if let Some(img) = gpu.read_texture(present, crate::nvn::api::texture_ref_gen(present), 0, 0) {
        format::write_bin(&dir.join("presented.bin"), &img)?;
    }

    // Textures only the GPU holds, inside the captured memory.
    let covered = |a: u64, len: u64| {
        let i = ranges.partition_point(|r| r.0 <= a);
        i > 0 && ranges[i - 1].1 >= a + len
    };
    let mut tw = SeqWriter::create(&dir.join("textures.bin"))?;
    let (mut n_tex, mut tex_bytes, mut outside_tex) = (0usize, 0usize, 0usize);
    let mut err = Ok(());
    let mut add = |t: crate::gpu::GpuOnlyTexture| {
        let len = crate::nvn::layout::compute_layout(&t.params).total;
        if !covered(t.storage as u64, len) {
            outside_tex += 1;
            return;
        }
        n_tex += 1;
        tex_bytes += t.texels.data.len();
        if err.is_ok() {
            err = tw.push(&GpuTexture {
                storage: t.storage as u64,
                params: t.params,
                level: t.level,
                layer: t.layer,
                last_written: t.last_written,
                texels: t.texels,
            });
        }
    };
    let skipped = match START_TEXTURES.lock().unwrap().take() {
        Some((start, skipped)) => {
            start.into_iter().for_each(&mut add);
            skipped
        }
        None => gpu.gpu_only_textures(&mut add),
    };
    err?;
    tw.finish()?;

    let mut mw = MemoryWriter::create(&dir.join("memory.bin"), ranges.len())?;
    let mut unreadable = 0u64;
    for &(s, e) in &ranges {
        mw.begin_range(s, e - s)?;
        // Readable up to here: asked once for a whole run of pages, as each answer costs time by the run's length.
        #[cfg(not(nx_native))]
        let mut readable_to = s as usize;
        for p in (s..e).step_by(PAGE) {
            #[cfg(nx_native)]
            let ok = unsafe { crate::guest::exec::crash_handler::readable_len(p as usize, PAGE) } == PAGE;
            #[cfg(not(nx_native))]
            let ok = {
                let page_end = p as usize + PAGE;
                if page_end > readable_to {
                    readable_to = p as usize + crate::platform::os::readable_len(p as usize, (e - p) as usize);
                }
                page_end <= readable_to
            };
            if ok {
                unsafe { crate::platform::os::ensure_committed(p as usize, PAGE) }; // it may be written to a file as it is
                mw.page(Some(unsafe { std::slice::from_raw_parts(p as *const u8, PAGE) }))?;
            } else {
                unreadable += 1;
                mw.page(None)?;
            }
        }
    }
    let (mem_bytes, zero_pages) = (mw.bytes, mw.zero_pages);
    mw.finish()?;

    let n_lists = lists.len();
    let n_ops: usize = lists.iter().map(|(_, o)| o.len()).sum();
    let frame = Frame {
        version: format::VERSION,
        title: crate::game::title_id().map(|t| format!("{t:016x}")).unwrap_or_default(),
        frame: n,
        frontend,
        submits: submits.to_vec(),
        lists,
        present: Some((present as u64, crop)),
    };
    format::write_bin(&dir.join("frame.bin"), &frame)?;
    Ok(format!(
        "{} submits, {} lists, {} commands; memory {} ranges, {} MB in pages ({} zero, {} unreadable; {} command ranges outside pools); {} GPU-only texture subresources ({} MB; {} outside captured memory, {} not readable)",
        submits.len(),
        n_lists,
        n_ops,
        ranges.len(),
        mem_bytes >> 20,
        zero_pages,
        unreadable,
        n_outside,
        n_tex,
        tex_bytes >> 20,
        outside_tex,
        skipped
    ))
}
