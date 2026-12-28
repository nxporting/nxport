// nvnCommandBufferReportCounter(TIMESTAMP): the report holds the time the GPU ran it, as on the Switch. Games size their
// dynamic resolution by a start / end pair per frame, read frames later. The CPU's time is written when the command is
// recorded; the watcher (inflight.rs) replaces it with the GPU's once the submit completed, before publishing its serial.
//
// Every command buffer of a submit (a chunk) has a timestamp at its begin and one at its end, and each report one where it
// is recorded, taken when all the work before it is done.

use std::sync::atomic::{AtomicU64, Ordering};

use ash::vk;

/// Timestamps of a submit for its chunks and reports. Chunks and reports past them are not timed: those reports keep the
/// CPU's time.
pub(super) const QUERIES: u32 = 4096;

/// The GPU's timestamp counter against the host clock (platform::clock): one reading of both, and the counter's rate. One
/// reading serves the whole run, so spans between timestamps are exactly the counter's.
#[derive(Clone, Copy)]
pub(super) struct Calibration {
    ticks: u64,
    ns: u64,
    /// Nanoseconds per tick.
    period: f64,
    /// Bits the counter has (timestampValidBits); it wraps past them.
    bits: u32,
}

impl Calibration {
    /// Reads both clocks (VK_EXT_calibrated_timestamps); None where the queue has no timestamps or the counter cannot be
    /// read: reports then keep the CPU's time.
    pub(super) unsafe fn new(entry: &ash::Entry, instance: &ash::Instance, pdev: vk::PhysicalDevice, device: &ash::Device, bits: u32, period: f32) -> Option<Calibration> {
        if bits == 0 || !(period > 0.0) {
            return None;
        }
        let domains = ash::ext::calibrated_timestamps::Instance::new(entry, instance).get_physical_device_calibrateable_time_domains(pdev).ok()?;
        if !domains.contains(&vk::TimeDomainEXT::DEVICE) {
            return None;
        }
        let ext = ash::ext::calibrated_timestamps::Device::new(instance, device);
        let before = crate::platform::clock::now_ns();
        let (t, _) = ext.get_calibrated_timestamps(&[vk::CalibratedTimestampInfoEXT::default().time_domain(vk::TimeDomainEXT::DEVICE)]).ok()?;
        let after = crate::platform::clock::now_ns();
        Some(Calibration { ticks: t[0], ns: before + (after - before) / 2, period: period as f64, bits })
    }

    /// The host clock when the counter read `ticks`, for a reading taken around host time `now`: of the times the counter
    /// had that value (once per wrap), the nearest to `now`.
    fn host_ns(&self, ticks: u64, now: u64) -> u64 {
        let wrap = 1i128 << self.bits;
        let since = ticks as i128 - self.ticks as i128;
        let expected = ((now as i128 - self.ns as i128) as f64 / self.period) as i128;
        let since = since + (expected - since + wrap / 2).div_euclid(wrap) * wrap;
        (self.ns as i128 + (since as f64 * self.period) as i128).max(0) as u64
    }
}

/// The GPU's clock as the game sees it: on the Switch the game submits faster than the GPU runs, so a span between two of
/// its timestamps is GPU work; here the GPU idles between chunks while the next is still being recorded. Each chunk, in
/// execution order, adds the gap before it to the idle left out of the times in it and after it.
#[derive(Default)]
pub(super) struct GameClock {
    last_end: u64,
    idle: u64,
}

impl GameClock {
    /// A chunk ran from `begin` to `end` (host ns): the idle to leave out of the times in it. None, and no change, if it
    /// was not timed (a zero time, or an end before its begin).
    fn chunk(&mut self, begin: u64, end: u64) -> Option<u64> {
        if begin == 0 || end < begin {
            return None;
        }
        if self.last_end > 0 && begin > self.last_end {
            self.idle += begin - self.last_end;
        }
        self.last_end = self.last_end.max(end);
        Some(self.idle)
    }
}

/// A TIMESTAMP report: its query, the host address it writes, and the CPU's time written there when it was recorded.
struct Report {
    query: u32,
    host: usize,
    provisional: u64,
}

/// A command buffer's queries and the reports in it.
pub(super) struct Chunk {
    begin: u32,
    end: u32,
    reports: Vec<Report>,
}

/// The queries of the submit being recorded (indices from 0 to QUERIES).
#[derive(Default)]
pub(super) struct Marks {
    used: u32,
    /// 0: the submit is not timed.
    capacity: u32,
    /// The last of `chunks` is being recorded.
    open: bool,
    chunks: Vec<Chunk>,
}

impl Marks {
    /// A submit begins.
    pub(super) fn begin_submit(&mut self, timed: bool) {
        *self = Marks { capacity: if timed { QUERIES } else { 0 }, ..Marks::default() };
    }

    /// A chunk begins: the query for its begin.
    pub(super) fn begin_chunk(&mut self) -> Option<u32> {
        self.open = self.used + 2 <= self.capacity;
        if !self.open {
            return None;
        }
        let begin = self.used;
        self.used += 2;
        self.chunks.push(Chunk { begin, end: begin + 1, reports: Vec::new() });
        Some(begin)
    }

    /// The chunk ends: the query for its end.
    pub(super) fn end_chunk(&mut self) -> Option<u32> {
        std::mem::take(&mut self.open).then(|| self.chunks.last().map(|c| c.end)).flatten()
    }

    /// A TIMESTAMP report wrote `provisional` to `host`: its query.
    pub(super) fn report(&mut self, host: usize, provisional: u64) -> Option<u32> {
        self.superseded(host);
        if !self.open || self.used >= self.capacity {
            return None;
        }
        let query = self.used;
        self.used += 1;
        self.chunks.last_mut()?.reports.push(Report { query, host, provisional });
        Some(query)
    }

    /// Another report of the submit writes `host`: earlier ones there are not written again.
    pub(super) fn superseded(&mut self, host: usize) {
        for c in &mut self.chunks {
            c.reports.retain(|r| r.host != host);
        }
    }

    /// The submit ends: its chunks, for resolve.
    pub(super) fn take(&mut self) -> Vec<Chunk> {
        std::mem::take(&mut self.chunks)
    }
}

/// Queries `chunks` use (from 0).
pub(super) fn used(chunks: &[Chunk]) -> usize {
    chunks.iter().map(|c| c.reports.last().map_or(c.end, |r| r.query.max(c.end)) as usize + 1).max().unwrap_or(0)
}

/// A submit completed: writes its TIMESTAMP reports with the GPU's times, from the values of its queries.
pub(super) unsafe fn resolve(cal: &Calibration, clock: &mut GameClock, chunks: &[Chunk], ticks: &[u64]) {
    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let log = *LOG.get_or_init(|| crate::settings::get().log.log_timestamps);
    let now = crate::platform::clock::now_ns();
    // An unwritten query (zero) has no time.
    let at = |q: u32| match ticks.get(q as usize) {
        None | Some(0) => 0,
        Some(&t) => cal.host_ns(t, now),
    };
    for c in chunks {
        let Some(idle) = clock.chunk(at(c.begin), at(c.end)) else { continue };
        for r in &c.reports {
            let ns = at(r.query).saturating_sub(idle);
            if ns == 0 {
                continue;
            }
            let written = replace(r.host, r.provisional, ns);
            if log {
                println!(
                    "[ts-gpu] f{} addr {:#x} t {:.3} ms (recorded {:.3} ms, idle left out {:.3} ms{})",
                    super::VULKAN.frames.load(Ordering::Relaxed),
                    r.host,
                    ns as f64 / 1e6,
                    r.provisional as f64 / 1e6,
                    idle as f64 / 1e6,
                    if written { "" } else { ", overwritten since" }
                );
            }
        }
    }
}

/// Writes `ns` as the time of the report at host address `host` (16-byte aligned: NVN's counter alignment).
unsafe fn replace(host: usize, provisional: u64, ns: u64) -> bool {
    host % 16 == 0
        && exchange(|| &*(crate::gpu::report_guard::engine_ptr(host) as *const [AtomicU64; 2]), provisional, ns, || super::guard::note_write(host, 16))
}

/// Writes `ns` as a TIMESTAMP report's time if it still holds a zero count and the time `provisional`: anything written
/// there since (a later submit's report, the game) stays, also what comes in between. `writing` runs before the write;
/// `words` gives the report's place anew after it.
fn exchange<'a>(words: impl Fn() -> &'a [AtomicU64; 2], provisional: u64, ns: u64, writing: impl FnOnce()) -> bool {
    let [count, time] = words();
    if count.load(Ordering::Acquire) != 0 || time.load(Ordering::Acquire) != provisional {
        return false;
    }
    writing();
    words()[1].compare_exchange(provisional, ns, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_between_chunks_and_submits_are_left_out() {
        let mut c = GameClock::default();
        assert_eq!(c.chunk(1000, 1100), Some(0), "nothing before the first chunk");
        assert_eq!(c.chunk(1150, 1200), Some(50), "a gap between chunks");
        assert_eq!(c.chunk(1200, 1300), Some(50), "back to back");
        assert_eq!(c.chunk(5000, 5010), Some(3750), "a gap between submits");
        // A pair around all of it spans the work alone.
        assert_eq!((5010 - 3750) - 1000, 100 + 50 + 100 + 10);
    }

    #[test]
    fn overlapping_and_out_of_order_chunks_add_no_idle() {
        let mut c = GameClock::default();
        c.chunk(1000, 1500);
        assert_eq!(c.chunk(1400, 1450), Some(0), "begins and ends inside the one before");
        assert_eq!(c.chunk(900, 950), Some(0), "earlier than the one before");
        assert_eq!(c.chunk(1510, 1600), Some(10), "the gap is from the latest end");
    }

    #[test]
    fn untimed_chunks_change_nothing() {
        let mut c = GameClock::default();
        assert_eq!(c.chunk(0, 0), None);
        c.chunk(1000, 1100);
        assert_eq!(c.chunk(0, 1200), None);
        assert_eq!(c.chunk(1200, 0), None);
        assert_eq!(c.chunk(1110, 1200), Some(10));
    }

    #[test]
    fn ticks_convert_across_wraps() {
        let cal = Calibration { ticks: 1000, ns: 5_000_000, period: 10.0, bits: 36 };
        assert_eq!(cal.host_ns(1100, 5_002_000), 5_001_000);
        assert_eq!(cal.host_ns(900, 5_000_000), 4_999_000, "before the calibration");
        let wrap = (1u64 << 36) * 10;
        assert_eq!(cal.host_ns(1100, 5_000_000 + 3 * wrap), 5_001_000 + 3 * wrap);
        assert_eq!(cal.host_ns(0, 5_000_000 + wrap), 5_000_000 - 10_000 + wrap, "just wrapped");
        let cal = Calibration { ticks: u64::MAX, ns: 5_000_000, period: 1.0, bits: 64 };
        assert_eq!(cal.host_ns(99, 5_000_000), 5_000_100);
    }

    #[test]
    fn reports_go_to_their_chunk_and_the_last_at_an_address_counts() {
        let mut m = Marks::default();
        m.begin_submit(true);
        assert_eq!(m.begin_chunk(), Some(0));
        assert_eq!(m.report(0x100, 1), Some(2));
        assert_eq!(m.report(0x200, 2), Some(3));
        assert_eq!(m.end_chunk(), Some(1));
        assert_eq!(m.end_chunk(), None);
        assert_eq!(m.begin_chunk(), Some(4));
        assert_eq!(m.report(0x100, 3), Some(6));
        m.superseded(0x200);
        assert_eq!(m.end_chunk(), Some(5));
        let chunks = m.take();
        assert_eq!(used(&chunks), 7);
        assert!(chunks[0].reports.is_empty());
        assert_eq!(chunks[1].reports.iter().map(|r| (r.query, r.host, r.provisional)).collect::<Vec<_>>(), [(6, 0x100, 3)]);
        m.begin_submit(false);
        assert_eq!((m.begin_chunk(), m.report(0x100, 1), m.end_chunk()), (None, None, None));
    }

    #[test]
    fn a_report_written_again_keeps_the_newer_value() {
        let report = |a: u64, b: u64| [AtomicU64::new(a), AtomicU64::new(b)];
        let read = |r: &[AtomicU64; 2]| [r[0].load(Ordering::Relaxed), r[1].load(Ordering::Relaxed)];
        let r = report(0, 7);
        assert!(exchange(|| &r, 7, 50, || ()));
        assert_eq!(read(&r), [0, 50]);
        assert!(!exchange(|| &r, 7, 60, || ()));
        assert_eq!(read(&r), [0, 50]);
        let r = report(3, 7);
        assert!(!exchange(|| &r, 7, 60, || ()), "another counter's report");
        assert_eq!(read(&r), [3, 7]);
        let r = report(0, 7);
        let newer = || r.iter().for_each(|w| w.store(9, Ordering::Relaxed));
        assert!(!exchange(|| &r, 7, 60, newer), "written between the look and the write");
        assert_eq!(read(&r), [9, 9]);
    }
}
