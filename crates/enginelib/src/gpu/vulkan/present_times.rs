// When the window's frames reach the screen, for vsync pacing in whole refreshes (nvn/api/window.rs pacing_shown):
// VK_KHR_present_id numbers the presents and a thread waits for each with VK_KHR_present_wait, so presenting itself never
// does. A swapchain may be presented to while it is waited on, but not destroyed (`forget` comes first).

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use ash::vk;

/// How long one present is waited for. A window that is covered or minimized may show nothing: its frames have no time.
const TIMEOUT_NS: u64 = 100_000_000;

/// Frames further apart than this are not two frames of one motion (as on Metal, present.rs).
const LONGEST_GAP: f64 = 1.0;

#[derive(Default)]
struct State {
    /// Presents not waited for yet, oldest first.
    queue: VecDeque<(vk::SwapchainKHR, u64)>,
    /// The swapchain the thread is waiting on now.
    waiting: Option<vk::SwapchainKHR>,
}

type Shared = Arc<(Mutex<State>, Condvar)>;

pub(super) struct PresentTimes {
    shared: Shared,
    last_id: u64,
}

impl PresentTimes {
    pub(super) fn new(wait: ash::khr::present_wait::Device) -> Option<PresentTimes> {
        let shared = Shared::default();
        let theirs = shared.clone();
        std::thread::Builder::new().name("vk-present-times".into()).spawn(move || run(&wait, &theirs)).ok()?;
        Some(PresentTimes { shared, last_id: 0 })
    }

    /// The number of the next present: they increase over every swapchain of the window.
    pub(super) fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// The present numbered `id` was queued.
    pub(super) fn presented(&self, chain: vk::SwapchainKHR, id: u64) {
        let (state, changed) = &*self.shared;
        state.lock().unwrap().queue.push_back((chain, id));
        changed.notify_all();
    }

    /// `chain` is about to be destroyed: nothing waits on it any more when this returns.
    pub(super) fn forget(&self, chain: vk::SwapchainKHR) {
        let (state, changed) = &*self.shared;
        let mut s = state.lock().unwrap();
        s.queue.retain(|&(c, _)| c != chain);
        while s.waiting == Some(chain) {
            s = changed.wait(s).unwrap();
        }
    }
}

fn run(wait: &ash::khr::present_wait::Device, shared: &Shared) {
    let (state, changed) = &**shared;
    // The last frame shown and when. A frame whose time is not known leaves no gap for the next one.
    let mut last: Option<(u64, Instant)> = None;
    loop {
        let (chain, id) = {
            let mut s = state.lock().unwrap();
            loop {
                if let Some(next) = s.queue.pop_front() {
                    s.waiting = Some(next.0);
                    break next;
                }
                s = changed.wait(s).unwrap();
            }
        };
        // SAFETY: the swapchain lives until `forget`, which waits for `waiting` to be cleared.
        let wait_for = |ns: u64| unsafe { wait.wait_for_present(chain, id, ns) };
        // A frame that was on the screen before the wait began got there at a time nobody saw.
        let result = match wait_for(0) {
            Err(vk::Result::TIMEOUT) => wait_for(TIMEOUT_NS),
            _ => Err(vk::Result::NOT_READY),
        };
        let shown = result.is_ok().then(Instant::now);
        {
            let mut s = state.lock().unwrap();
            s.waiting = None;
            // Nothing is being shown: the frames queued meanwhile are not waited for one by one.
            if result == Err(vk::Result::TIMEOUT) {
                s.queue.clear();
            }
        }
        changed.notify_all();
        let gap = match (last, shown) {
            (Some((before, at)), Some(now)) if before + 1 == id => Some(now.duration_since(at).as_secs_f64()),
            _ => None,
        };
        last = shown.map(|now| (id, now));
        if let Some(gap) = gap.filter(|&g| g < LONGEST_GAP) {
            crate::nvn::api::pacing_shown(gap);
            if crate::settings::get().log.log_frame_pacing {
                println!("[frame-pacing] present {id} shown {:.2} ms after the one before", gap * 1e3);
            }
        }
    }
}
