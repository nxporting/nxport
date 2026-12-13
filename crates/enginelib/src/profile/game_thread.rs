// Work to be done on the game's threads. Game code expects to run on a game thread (its thread-local state, its heaps), so
// it is queued here, and the game runs it once a frame from a module retail leaves empty (GameToolModule): the profile calls
// run_pending there, and run_between_frames between two frames.

use std::sync::Mutex;

type Job = Box<dyn FnOnce() + Send>;

static QUEUE: Mutex<Vec<Job>> = Mutex::new(Vec::new());

/// Queue `job` for the game.
pub fn post(job: impl FnOnce() + Send + 'static) {
    if let Ok(mut q) = QUEUE.lock() {
        q.push(Box::new(job));
    }
}

static EACH_FRAME: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

/// Has the game run `f` every frame, after the queued jobs.
pub fn each_frame(f: fn()) {
    if let Ok(mut all) = EACH_FRAME.lock() {
        all.push(f);
    }
}

/// Runs the queued jobs. Called by the game, once a frame.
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

static BETWEEN: Mutex<(Vec<Job>, Vec<fn()>)> = Mutex::new((Vec::new(), Vec::new()));

/// Queue `job` for the game's main thread, between two frames: what is drawn from meanwhile must not change.
pub fn post_between_frames(job: impl FnOnce() + Send + 'static) {
    if let Ok(mut b) = BETWEEN.lock() {
        b.0.push(Box::new(job));
    }
}

/// Has the game's main thread run `f` between every two frames, after the jobs queued for then.
pub fn between_frames(f: fn()) {
    if let Ok(mut b) = BETWEEN.lock() {
        b.1.push(f);
    }
}

/// Runs what is to run between two frames. Called by the game's main thread then.
pub fn run_between_frames() {
    let (jobs, each) = match BETWEEN.lock() {
        Ok(mut b) => (std::mem::take(&mut b.0), b.1.clone()),
        Err(_) => return,
    };
    for job in jobs {
        job();
    }
    for f in each {
        f();
    }
}
