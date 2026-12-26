// engine::event::EventMgr: plays events. A request names an EventSetting row; the manager loads that row's
// EventSettingParam and queues the event, as the sequence node SeqOneShotRequestEvent asks for one.

use crate::guest::memory::read_u64;
use crate::profile::given::{in_main, Given};

/// Where a version keeps it (main + offset).
pub struct At {
    /// The static holding the manager.
    pub instance: usize,
    /// A request's size, constructor (request) and the manager's request call (manager, request) -> taken.
    pub request_size: usize,
    pub request_init: usize,
    pub request: usize,
    /// The request's event name (a FixedSafeString) and the game's string copy (string, &source, length; -1 = to the end)
    /// -> the length copied, cut to the buffer.
    pub request_name: usize,
    pub string_copy: usize,
    /// The request's handles and their destructor (handle).
    pub request_handles: [usize; 2],
    pub handle_destroy: usize,
}

pub static AT: Given<At> = Given::new();

/// The game's EventMgr.
#[derive(Clone, Copy)]
pub struct EventMgr(u64);

impl EventMgr {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        read_u64(in_main(AT.get()?.instance)).filter(|&m| m != 0).map(Self)
    }

    /// Requests the event `name` (an EventSetting row), as SeqOneShotRequestEvent does: whether the manager took it.
    /// On the game's thread.
    pub fn request(&self, name: &str) -> bool {
        let Some(a) = AT.get() else { return false };
        // 16-byte aligned, as the stack the game builds it on.
        let mut req = vec![0u128; a.request_size.div_ceil(16)];
        let base = req.as_mut_ptr() as u64;
        // SAFETY: the game's request, built by its constructor, named, handed to its manager and destroyed as the
        // node does; the buffer outlives every call.
        unsafe {
            crate::guest::call(in_main(a.request_init) as usize, &[base]);
            let source = std::ffi::CString::new(name).unwrap_or_default();
            let top = source.as_ptr() as u64;
            let copied = crate::guest::call(in_main(a.string_copy) as usize, &[base + a.request_name as u64, &top as *const u64 as u64, u64::from(u32::MAX)]);
            let taken = copied as u32 as usize == name.len() && crate::guest::call(in_main(a.request) as usize, &[self.0, base]) & 1 != 0;
            for h in a.request_handles {
                crate::guest::call(in_main(a.handle_destroy) as usize, &[base + h as u64]);
            }
            taken
        }
    }
}
