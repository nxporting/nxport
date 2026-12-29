// The state an NVN queue keeps between submits, which a backend swaps when submits alternate between queues: whether
// rendering is enabled (SetRenderEnable and its conditional form share it) and the texture and sampler pools handles
// resolve in. A queue starts with rendering enabled and the first pool of each kind.

use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct QueueState {
    pub render_enabled: bool,
    pub texture_pool: u32,
    pub sampler_pool: u32,
}

impl Default for QueueState {
    fn default() -> Self {
        QueueState { render_enabled: true, texture_pool: 0, sampler_pool: 0 }
    }
}

#[derive(Default)]
pub struct Queues {
    current: Option<u64>,
    saved: HashMap<u64, QueueState>,
}

impl Queues {
    /// Commands continue on `queue` (`new`: initialized since its last submit); `now` is the state the previous queue
    /// leaves. The state to continue with.
    pub fn switch(&mut self, queue: u64, new: bool, now: QueueState) -> QueueState {
        if let Some(previous) = self.current.replace(queue) {
            if previous != queue {
                self.saved.insert(previous, now);
            }
        } else if !new {
            // Commands that ran before any queue was named belong to this one.
            return now;
        }
        if new {
            self.saved.remove(&queue);
            return QueueState::default();
        }
        self.saved.remove(&queue).unwrap_or(now)
    }
}
