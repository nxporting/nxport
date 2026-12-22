// Registry of NVN programs: for each program object, its stages (code and control section, as the game gave
// nvnProgramSetShaders[Ext]) with their translated stage from the shader cache. Draws look programs up by address.
//
// With --dump-shaders=dir, every distinct stage's control section and its code with the constant bank after it
// are written to `dir` (code size isn't passed through NVN; the Maxwell decompiler follows control
// flow from the entry so an over-long window is fine).

use rustc_hash::FxHashMap as HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::shader_cache::{self, CachedStage};

#[derive(Clone, Copy, Debug)]
pub struct StageCode {
    pub data: u64, // NVNbufferAddress == host pointer of the code (starts with the 0x50-byte SPH)
    pub control: u64, // host pointer to the GLSLC control section
    /// Translated Metal stage from the AOT shader cache, if this exact code is in it.
    pub cached: Option<&'static CachedStage>,
}

static CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_MISSES: AtomicU64 = AtomicU64::new(0);
/// Stages the cache lacked that were translated here (counted in the hits too).
static CACHE_TRANSLATED: AtomicU64 = AtomicU64::new(0);

static PROGRAMS: OnceLock<Mutex<HashMap<usize, std::sync::Arc<Vec<StageCode>>>>> = OnceLock::new();
static DUMPED: OnceLock<Mutex<std::collections::HashSet<u64>>> = OnceLock::new();

/// Bytes to dump of a stage's GLSLC control section: its full size (the u32 at +0x20, as --dump-ctrl reads it;
/// the cbuf 1 offset the cache builder needs sits at +0x700), or nothing without a control section.
unsafe fn control_section_len(control: usize) -> usize {
    if control < 0x1_0000_0000 {
        return 0;
    }
    (*((control + 0x20) as *const u32) as usize).clamp(0x400, 0x4000)
}

fn programs() -> &'static Mutex<HashMap<usize, std::sync::Arc<Vec<StageCode>>>> {
    PROGRAMS.get_or_init(|| Mutex::new(HashMap::default()))
}

pub fn register(program: usize, stages: &[crate::gpu::ShaderStage]) {
    let mut stages: Vec<StageCode> = stages
        .iter()
        .map(|s| StageCode {
            data: s.data,
            control: s.control,
            cached: None,
        })
        .collect();
    // Stages the cache lacks, or whose library is still to be compiled from source, are made on the translation threads;
    // the program's first use waits for them
    // (stages()). Translating them here, one by one on the game's loading thread, would hold BotW 1.9.0 on a black
    // screen.
    let mut pending = Vec::new();
    for (i, st) in stages.iter_mut().enumerate() {
        let queued = st.data >= 0x1_0000_0000 && crate::settings::get().graphics.dynamic_shaders;
        st.cached = unsafe { if queued { shader_cache::lookup_compiled(st.data) } else { shader_cache::lookup(st.data) } };
        if st.cached.is_none() && queued {
            pending.push((i, queue_translation(st.data, st.control, i)));
            continue;
        }
        account(program, st, i, false);
    }
    if let Some(dir) = &crate::settings::get().dump.dump_shaders {
        let dumped = DUMPED.get_or_init(|| Mutex::new(Default::default()));
        let mut seen = dumped.lock().unwrap();
        let _ = std::fs::create_dir_all(&dir);
        for (i, st) in stages.iter().enumerate() {
            if st.data < 0x1_0000_0000 || !seen.insert(st.data) {
                continue;
            }
            unsafe {
                // Stages near the end of a mapping: a fixed window would read past it.
                let code = std::slice::from_raw_parts(st.data as *const u8, crate::guest::exec::crash_handler::readable_len(st.data as usize, crate::gpu::stage_extent(st.control)));
                let ctrl = std::slice::from_raw_parts(
                    st.control as *const u8,
                    control_section_len(st.control as usize),
                );
                let tag = format!("{:012x}", st.data);
                let _ = std::fs::write(dir.join(format!("{}_s{}.code", tag, i)), code);
                let _ = std::fs::write(dir.join(format!("{}_s{}.ctrl", tag, i)), ctrl);
            }
        }
    }
    // --dump-ctrl=dir: the full GLSLC control section of each distinct stage (size at +0x20), named by the code's
    // weak cache hash so it can be matched with shader_cache/index.txt offline.
    if let Some(dir) = &crate::settings::get().dump.dump_ctrl {
        static SEEN: OnceLock<Mutex<std::collections::HashSet<u64>>> = OnceLock::new();
        let mut seen = SEEN
            .get_or_init(|| Mutex::new(Default::default()))
            .lock()
            .unwrap();
        let _ = std::fs::create_dir_all(&dir);
        for st in stages.iter() {
            if st.data < 0x1_0000_0000 || st.control < 0x1_0000_0000 || !seen.insert(st.data) {
                continue;
            }
            unsafe {
                let size = (*((st.control + 0x20) as *const u32) as usize).clamp(0x100, 0x4000);
                let ctrl = std::slice::from_raw_parts(st.control as *const u8, size);
                let weak =
                    shader_cache::fnv1a64(std::slice::from_raw_parts(st.data as *const u8, 0x130));
                let _ = std::fs::write(dir.join(format!("{:016x}.ctrl", weak)), ctrl);
            }
        }
    }
    programs()
        .lock()
        .unwrap()
        .insert(program, std::sync::Arc::new(stages));
    if pending.is_empty() {
        pending_programs().lock().unwrap().remove(&program);
    } else {
        pending_programs().lock().unwrap().insert(program, pending);
    }
}

/// Counts a stage's cache result, logs a miss and writes the missing stage out (dump_missing).
fn account(program: usize, st: &StageCode, i: usize, translated: bool) {
    if translated {
        CACHE_TRANSLATED.fetch_add(1, Ordering::Relaxed);
    }
    let (hits, misses) = match st.cached {
        Some(_) => (
            CACHE_HITS.fetch_add(1, Ordering::Relaxed) + 1,
            CACHE_MISSES.load(Ordering::Relaxed),
        ),
        None => (
            CACHE_HITS.load(Ordering::Relaxed),
            CACHE_MISSES.fetch_add(1, Ordering::Relaxed) + 1,
        ),
    };
    if st.cached.is_none() && misses <= 400 {
        let weak = if st.data >= 0x1_0000_0000 {
            shader_cache::fnv1a64(unsafe {
                std::slice::from_raw_parts(st.data as *const u8, 0x130)
            })
        } else {
            0
        };
        println!(
            "[shader-cache] MISS program=0x{:x} stage#{} data=0x{:x} weak={:016x}",
            program, i, st.data, weak
        );
    }
    if st.cached.is_none() {
        dump_missing(st, i);
    }
    if (hits + misses) % 500 == 0 {
        println!(
            "[shader-cache] {} hits ({} translated here, not in the cache) / {} misses over {} stages",
            hits,
            CACHE_TRANSLATED.load(Ordering::Relaxed),
            misses,
            hits + misses
        );
    }

}

/// A translation queued for the translation threads: the stage, whether a thread has taken it, its result once done.
struct TranslationJob {
    data: u64,
    control: u64,
    index: usize,
    taken: std::sync::atomic::AtomicBool,
    /// Moved to the front of the queue (a draw skipped while it was queued).
    urgent: std::sync::atomic::AtomicBool,
    result: Mutex<Option<Option<&'static CachedStage>>>,
    done: std::sync::Condvar,
}
type Translation = std::sync::Arc<TranslationJob>;

impl TranslationJob {
    /// Translates the stage if no thread has taken it yet (false: another thread has).
    fn run(&self) -> bool {
        if self.taken.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return false;
        }
        // A stage of the cache or of earlier starts is compiled from its source; any other is translated.
        let r = unsafe {
            shader_cache::lookup(self.data).or_else(|| shader_cache::lookup_or_translate_dynamic(self.data, self.control, self.index))
        };
        *self.result.lock().unwrap() = Some(r);
        self.done.notify_all();
        true
    }

    fn done(&self) -> bool {
        self.result.lock().unwrap().is_some()
    }

    /// Moved to the front of the queue: a draw was skipped for it and will be again until it is done.
    fn hurry(self: &std::sync::Arc<Self>) {
        if self.taken.load(std::sync::atomic::Ordering::Acquire) || self.urgent.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return;
        }
        let mut q = queue().0.lock().unwrap();
        if let Some(job) = q.iter().position(|j| std::sync::Arc::ptr_eq(j, self)).and_then(|at| q.remove(at)) {
            q.push_front(job);
        }
    }

    /// The result, translating the stage here when it is still waiting in the queue: a draw needs it now, and the
    /// queue holds every stage registered before it (games register thousands while loading).
    fn wait(&self) -> Option<&'static CachedStage> {
        self.run();
        let mut r = self.result.lock().unwrap();
        while r.is_none() {
            r = self.done.wait(r).unwrap();
        }
        r.unwrap()
    }
}

/// The stages waiting for the translation threads, in order, and the threads' wake-up.
fn queue() -> &'static (Mutex<std::collections::VecDeque<Translation>>, std::sync::Condvar) {
    static QUEUE: OnceLock<(Mutex<std::collections::VecDeque<Translation>>, std::sync::Condvar)> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let n = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).max(2);
        for k in 0..n {
            let _ = std::thread::Builder::new().name(format!("shader-translate-{k}")).spawn(move || loop {
                let job = {
                    let (q, cv) = queue();
                    let mut q = q.lock().unwrap();
                    loop {
                        match q.pop_front() {
                            Some(job) => break job,
                            None => q = cv.wait(q).unwrap(),
                        }
                    }
                };
                job.run();
                in_flight().lock().unwrap().remove(&job.data);
                crate::gpu::pipeline_list::stage_done();
            });
        }
        Default::default()
    })
}

/// Translations queued or running, by stage address: one job per stage.
fn in_flight() -> &'static Mutex<HashMap<u64, Translation>> {
    static IN_FLIGHT: OnceLock<Mutex<HashMap<u64, Translation>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(Default::default)
}

/// Queues the translation of a stage the cache lacks (one job per stage address while it runs).
fn queue_translation(data: u64, control: u64, index: usize) -> Translation {
    if let Some(t) = in_flight().lock().unwrap().get(&data) {
        return t.clone();
    }
    let t: Translation = std::sync::Arc::new(TranslationJob {
        data,
        control,
        index,
        taken: Default::default(),
        urgent: Default::default(),
        result: Mutex::new(None),
        done: Default::default(),
    });
    in_flight().lock().unwrap().insert(data, t.clone());
    crate::gpu::pipeline_list::stage_queued();
    let (q, cv) = queue();
    q.lock().unwrap().push_back(t.clone());
    cv.notify_one();
    t
}

/// Programs whose stages are still being translated: (stage index, its translation).
fn pending_programs() -> &'static Mutex<HashMap<usize, Vec<(usize, Translation)>>> {
    static P: OnceLock<Mutex<HashMap<usize, Vec<(usize, Translation)>>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

/// A stage the cache lacks draws nothing (its program's draws are skipped): write it to
/// shader_dump_missing/ in the game's data directory (named by weak hash, once) so the next cache build (nxport-builder
/// shaders build with that directory) translates it. Every play session collects what it was missing; games use stage
/// variants that depend on settings and places. --no-miss-dump disables it; --miss-dump-dir picks the directory.
fn dump_missing(st: &StageCode, index: usize) {
    static OFF: OnceLock<bool> = OnceLock::new();
    if *OFF.get_or_init(|| crate::settings::get().files.no_miss_dump) || st.data < 0x1_0000_0000 {
        return;
    }
    static DIR: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    let Some(dir) = DIR
        .get_or_init(|| crate::settings::get().files.miss_dump_dir.clone().or_else(|| crate::profile::data_subdir("shader_dump_missing")))
        .as_ref()
    else {
        return;
    };
    unsafe {
        let weak = shader_cache::fnv1a64(std::slice::from_raw_parts(st.data as *const u8, 0x130));
        let base = dir
            .join(format!("{:016x}_s{}", weak, index))
            .display()
            .to_string();
        if std::path::Path::new(&format!("{}.code", base)).exists() {
            return;
        }
        let _ = std::fs::create_dir_all(dir);
        // Stages near the end of a mapping: a fixed window would read past it.
        let code = std::slice::from_raw_parts(st.data as *const u8, crate::guest::exec::crash_handler::readable_len(st.data as usize, crate::gpu::stage_extent(st.control)));
        let ctrl = std::slice::from_raw_parts(
            st.control as *const u8,
            control_section_len(st.control as usize),
        );
        if std::fs::write(format!("{}.code", base), code).is_ok()
            && std::fs::write(format!("{}.ctrl", base), ctrl).is_ok()
        {
            println!("[shader-cache] missing stage written to {}.code (rebuild the cache to translate it)", base);
        }
    }
}

/// `program`'s stages when none is still being translated (Some(None) while one is: those are translated ahead of the
/// queue). A draw that may be skipped asks this instead of waiting (stages).
pub fn stages_if_ready(program: usize) -> Option<Option<std::sync::Arc<Vec<StageCode>>>> {
    let pending = pending_programs().lock().unwrap().get(&program).map(|w| w.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>());
    if let Some(jobs) = pending {
        if !jobs.iter().all(|t| t.done()) {
            jobs.iter().filter(|t| !t.done()).for_each(|t| t.hurry());
            return Some(None);
        }
    }
    stages(program).map(Some)
}

/// Shared, not copied: looked up for every draw.
pub fn stages(program: usize) -> Option<std::sync::Arc<Vec<StageCode>>> {
    let waiting = pending_programs().lock().unwrap().remove(&program);
    if let Some(waiting) = waiting {
        let mut stages = (*programs().lock().unwrap().get(&program)?.clone()).clone();
        for (i, t) in waiting {
            stages[i].cached = t.wait();
            account(program, &stages[i], i, stages[i].cached.is_some());
        }
        let stages = std::sync::Arc::new(stages);
        programs().lock().unwrap().insert(program, stages.clone());
        return Some(stages);
    }
    programs().lock().unwrap().get(&program).cloned()
}
