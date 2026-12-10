// Work the editor asks the game to do. Game code expects to run on a game thread (its thread-local state, its heaps),
// so the editor queues it here and the game's main thread runs it between two frames of its main loop, the way
// requests from the development tools were served on the game's own thread. The game's profile calls run_pending there.

use std::sync::Mutex;

type Job = Box<dyn FnOnce() + Send>;

static QUEUE: Mutex<Vec<Job>> = Mutex::new(Vec::new());

/// Queue `job` for the game's main thread.
pub fn post(job: impl FnOnce() + Send + 'static) {
    if let Ok(mut q) = QUEUE.lock() {
        q.push(Box::new(job));
    }
}

static EACH_FRAME: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

/// Has the game's main thread run `f` between every two frames, after the queued jobs.
pub fn each_frame(f: fn()) {
    if let Ok(mut all) = EACH_FRAME.lock() {
        all.push(f);
    }
}

/// Runs the queued jobs. Called on the game's main thread, between two frames.
pub fn run_pending() {
    let jobs = match QUEUE.lock() {
        Ok(mut q) => std::mem::take(&mut *q),
        Err(_) => return,
    };
    for job in jobs {
        job();
    }
    let each = EACH_FRAME.lock().map(|e| e.clone()).unwrap_or_default();
    for f in each {
        f();
    }
}
