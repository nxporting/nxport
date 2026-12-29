// Asynchronous graphics pipeline compilation for the Vulkan backend (--async-pipelines).
// Missing pipelines compile on worker threads (`vk-pipe-compileN`), the draw waits up to a per-frame budget
// (`--async-wait-us`), and the draw is skipped until the pipeline is ready.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use ash::vk;

use super::device::Dev;
use super::pipelines::{self, Desc};
use super::shader::Stage;

pub(super) fn is_async() -> bool {
    crate::host::overlay::is_async_shaders()
}

pub(super) enum AsyncPipe {
    Ready(vk::Pipeline),
    Pending,
    Failed,
}

enum SlotState {
    Pending,
    Running,
    Ready(vk::Pipeline),
    Failed,
}

struct Slot(Mutex<SlotState>, Condvar);

impl Slot {
    fn new() -> Arc<Slot> {
        Arc::new(Slot(Mutex::new(SlotState::Pending), Condvar::new()))
    }

    fn finish(&self, built: Option<vk::Pipeline>) {
        *self.0.lock().unwrap() = match built {
            Some(p) => SlotState::Ready(p),
            None => SlotState::Failed,
        };
        self.1.notify_all();
        crate::gpu::pipeline_list::runtime_pipeline_done();
    }
}

pub(super) struct PipeJob {
    pub dev: Arc<Dev>,
    pub desc: Desc,
    pub vstage: Stage,
    pub gstage: Option<Stage>,
    pub fstage: Option<Stage>,
    pub layout: vk::PipelineLayout,
    pub cache: vk::PipelineCache,
}

struct SendJob(PipeJob, Arc<Slot>);

unsafe impl Send for SendJob {}

#[derive(Default)]
struct Queue {
    draws: VecDeque<SendJob>,
    slots: HashMap<u64, Arc<Slot>>,
}

static ASYNC_QUEUE: OnceLock<(Mutex<Queue>, Condvar)> = OnceLock::new();
pub(super) static ASYNC_STARTED: AtomicU64 = AtomicU64::new(0);
pub(super) static ASYNC_SKIPS: AtomicU64 = AtomicU64::new(0);
pub(super) static ASYNC_WAITED_US: AtomicU64 = AtomicU64::new(0);
/// Draws that waited for their pipeline however long it took (wait_async_pipeline), and how long, for --log-hitch.
pub(super) static ASYNC_FULL_WAITS: AtomicU64 = AtomicU64::new(0);
pub(super) static ASYNC_FULL_WAIT_US: AtomicU64 = AtomicU64::new(0);

fn async_queue() -> &'static (Mutex<Queue>, Condvar) {
    ASYNC_QUEUE.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 3).clamp(1, 4));
        for i in 0..threads {
            std::thread::Builder::new()
                .name(format!("vk-async-compile{i}"))
                .spawn(move || loop {
                    let job = {
                        let (q, cv) = async_queue();
                        let mut g = q.lock().unwrap();
                        loop {
                            if let Some(j) = g.draws.pop_front() {
                                break j;
                            }
                            g = cv.wait(g).unwrap();
                        }
                    };
                    let SendJob(j, slot) = job;
                    let take = {
                        let mut st = slot.0.lock().unwrap();
                        if matches!(*st, SlotState::Pending) {
                            *st = SlotState::Running;
                            true
                        } else {
                            false
                        }
                    };
                    if take {
                        let res = unsafe {
                            pipelines::create(&j.dev, &j.desc, &j.vstage, j.gstage.as_ref(), j.fstage.as_ref(), j.layout, j.cache)
                        };
                        match res {
                            Ok(p) => {
                                pipelines::put(super::exec::hash_of(&j.desc), p, j.layout);
                                slot.finish(Some(p));
                            }
                            Err(_) => {
                                slot.finish(None);
                            }
                        }
                    }
                })
                .expect("spawn vk-async-compile thread");
        }
        (Mutex::new(Queue::default()), Condvar::new())
    })
}

pub(super) fn query_async_pipeline(key: u64, job: PipeJob) -> AsyncPipe {
    let (q, cv) = async_queue();
    let (slot, new) = {
        let mut g = q.lock().unwrap();
        match g.slots.get(&key) {
            Some(s) => (s.clone(), false),
            None => {
                let s = Slot::new();
                g.slots.insert(key, s.clone());
                (s, true)
            }
        }
    };
    if new {
        ASYNC_STARTED.fetch_add(1, Ordering::Relaxed);
        crate::gpu::pipeline_list::runtime_pipeline_started();
        let mut g = q.lock().unwrap();
        g.draws.push_back(SendJob(job, slot.clone()));
        drop(g);
        cv.notify_one();
    }

    static WAIT: OnceLock<u64> = OnceLock::new();
    let budget = *WAIT.get_or_init(|| crate::settings::get().graphics.async_wait_us);
    let left = budget.saturating_sub(ASYNC_WAITED_US.load(Ordering::Relaxed));
    let t0 = std::time::Instant::now();
    let g = slot.0.lock().unwrap();
    let (g, _) = slot
        .1
        .wait_timeout_while(
            g,
            std::time::Duration::from_micros(if new { left } else { 0 }),
            |s| matches!(s, SlotState::Pending | SlotState::Running),
        )
        .unwrap();
    ASYNC_WAITED_US.fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
    let r = match *g {
        SlotState::Ready(p) => AsyncPipe::Ready(p),
        SlotState::Failed => AsyncPipe::Failed,
        SlotState::Pending | SlotState::Running => AsyncPipe::Pending,
    };
    drop(g);
    if matches!(r, AsyncPipe::Pending) {
        ASYNC_SKIPS.fetch_add(1, Ordering::Relaxed);
    }
    r
}

/// Waits for the pipeline query_async_pipeline started for `key` to be made or to fail, however long it takes: for a
/// draw into a target not drawn every frame (exec.rs targets_recur), which a skip could leave undrawn for good.
pub(super) fn wait_async_pipeline(key: u64) -> AsyncPipe {
    let (q, _) = async_queue();
    let Some(slot) = q.lock().unwrap().slots.get(&key).cloned() else { return AsyncPipe::Failed };
    let t0 = std::time::Instant::now();
    let g = slot.1.wait_while(slot.0.lock().unwrap(), |s| matches!(s, SlotState::Pending | SlotState::Running)).unwrap();
    ASYNC_WAITED_US.fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
    ASYNC_FULL_WAITS.fetch_add(1, Ordering::Relaxed);
    ASYNC_FULL_WAIT_US.fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
    match *g {
        SlotState::Ready(p) => AsyncPipe::Ready(p),
        SlotState::Failed => AsyncPipe::Failed,
        SlotState::Pending | SlotState::Running => AsyncPipe::Pending,
    }
}

/// The state a graphics stage is translated with: a vertex stage's attributes it does not read count as float (its
/// translation then depends only on those it reads).
pub(super) fn stage_state(
    state: &sass2spv::accessor::GraphicsState,
    vertex: bool,
    inputs: Option<&[u32]>,
) -> Option<sass2spv::accessor::GraphicsState> {
    let mut s = state.clone();
    if let (true, Some(inputs)) = (vertex, inputs) {
        for (i, t) in s.attribute_types.iter_mut().enumerate() {
            if !inputs.contains(&(i as u32)) {
                *t = sass2spv::types::AttributeType::Float;
            }
        }
    }
    Some(s)
}

/// A graphics stage variant to translate off the draw thread: translating one (sass2spv, then its shader module) took
/// the draw thread tens of milliseconds while async pipelines spared it only the pipeline (Kirby and the Forgotten
/// Land: 46 ms for 6 stages in one frame). Its draws are skipped meanwhile, or wait, as for a pipeline.
pub(super) struct StageJob {
    pub dev: Arc<Dev>,
    pub code: Vec<u8>,
    pub prep: super::shader::Prep,
    pub known: Option<Arc<super::stage_cache::Known>>,
    pub state: sass2spv::accessor::GraphicsState,
    pub vertex: bool,
    pub base: u32,
    pub fragment_inputs: Option<u32>,
    pub discard_depth: bool,
}

pub(super) enum AsyncStage {
    Done(Result<Stage, String>),
    Pending,
}

struct StageSlot(Mutex<Option<Result<Stage, String>>>, Condvar);

struct SendStage(StageJob, Arc<StageSlot>);

unsafe impl Send for SendStage {}

#[derive(Default)]
struct StageQueue {
    jobs: VecDeque<SendStage>,
    slots: HashMap<(u64, u64), Arc<StageSlot>>,
}

static STAGE_QUEUE: OnceLock<(Mutex<StageQueue>, Condvar)> = OnceLock::new();

fn stage_queue() -> &'static (Mutex<StageQueue>, Condvar) {
    STAGE_QUEUE.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 3).clamp(1, 4));
        for i in 0..threads {
            std::thread::Builder::new()
                .name(format!("vk-async-stage{i}"))
                .spawn(move || loop {
                    let SendStage(j, slot) = {
                        let (q, cv) = stage_queue();
                        let mut g = q.lock().unwrap();
                        loop {
                            if let Some(j) = g.jobs.pop_front() {
                                break j;
                            }
                            g = cv.wait(g).unwrap();
                        }
                    };
                    let state_for = |inputs: Option<&[u32]>| stage_state(&j.state, j.vertex, inputs);
                    let r = unsafe {
                        super::shader::get(&j.dev, &j.code, j.prep, j.known.clone(), &state_for, 0, j.base, j.fragment_inputs, j.discard_depth, &[])
                    };
                    *slot.0.lock().unwrap() = Some(r);
                    slot.1.notify_all();
                    crate::gpu::pipeline_list::runtime_pipeline_done();
                })
                .expect("spawn vk-async-stage thread");
        }
        (Mutex::new(StageQueue::default()), Condvar::new())
    })
}

/// The translation of the stage variant `key` (the draw thread's stage key), queued with `job()` the first time it is
/// asked for: Done once translated (handed over once; the caller keeps it), Pending while it is not and `wait` is
/// false. `wait`: for a draw into a target not drawn every frame, which a skip could leave undrawn for good.
pub(super) fn query_stage(key: (u64, u64), wait: bool, job: impl FnOnce() -> StageJob) -> AsyncStage {
    let (q, cv) = stage_queue();
    let slot = {
        let mut g = q.lock().unwrap();
        match g.slots.get(&key) {
            Some(s) => s.clone(),
            None => {
                let s = Arc::new(StageSlot(Mutex::new(None), Condvar::new()));
                g.slots.insert(key, s.clone());
                g.jobs.push_back(SendStage(job(), s.clone()));
                drop(g);
                cv.notify_one();
                crate::gpu::pipeline_list::runtime_pipeline_started();
                s
            }
        }
    };
    let mut g = slot.0.lock().unwrap();
    if g.is_none() && wait {
        let t0 = std::time::Instant::now();
        g = slot.1.wait_while(g, |r| r.is_none()).unwrap();
        let us = t0.elapsed().as_micros() as u64;
        ASYNC_WAITED_US.fetch_add(us, Ordering::Relaxed);
        ASYNC_FULL_WAITS.fetch_add(1, Ordering::Relaxed);
        ASYNC_FULL_WAIT_US.fetch_add(us, Ordering::Relaxed);
    }
    match g.take() {
        Some(r) => {
            drop(g);
            q.lock().unwrap().slots.remove(&key);
            AsyncStage::Done(r)
        }
        None => {
            ASYNC_SKIPS.fetch_add(1, Ordering::Relaxed);
            AsyncStage::Pending
        }
    }
}
