// Frame history (--frame-history=N, with --captures): the backend keeps the last N presented frames at half resolution, and a journal
// of engine events per frame (render passes, clears, texture creations and uploads, dispatches, occlusion reports,
// conditional rendering). A capture (F9 / space, or --history-dump-at) writes them to the game's data folder,
// captures/history_<frame>/ (the Vulkan backend records the frames after a capture when none are kept):
// <frame>.ppm per frame and journal.txt, and logs the frames ranked by single-frame outlier pixels ([history]).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// Frames kept (0: off).
pub fn len() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| if crate::settings::get().dump.captures { crate::settings::get().dump.frame_history } else { 0 })
}

/// The frame being recorded and the kept frames: (presented frame, its events one per line, how many). One string per
/// frame, reused when the oldest is dropped: a String per event (thousands a frame) would cost milliseconds of
/// recording a frame, much of it in the heap.
static JOURNAL: Mutex<(String, usize, VecDeque<(u64, String, usize)>)> =
    Mutex::new((String::new(), 0, VecDeque::new()));
static REQUESTED: AtomicBool = AtomicBool::new(false);
/// Frames a backend is recording for a capture asked without a kept history (0: none).
static AHEAD: AtomicUsize = AtomicUsize::new(0);

/// A capture without a kept history records `frames` frames, with their journal (0: the recording is over).
pub fn record_ahead(frames: usize) {
    AHEAD.store(frames, Ordering::Relaxed);
    if frames == 0 {
        JOURNAL.lock().unwrap().2.clear();
    }
}

/// Frames whose journal is kept.
fn journaled() -> usize {
    len().max(AHEAD.load(Ordering::Relaxed))
}

#[inline]
pub fn journal_on() -> bool {
    len() > 0 || AHEAD.load(Ordering::Relaxed) > 0
}

/// Adds an event to the frame being recorded.
pub fn journal(line: impl FnOnce() -> String) {
    if journal_on() {
        let l = line();
        let mut j = JOURNAL.lock().unwrap();
        j.0.push_str(&l);
        j.0.push('\n');
        j.1 += 1;
    }
}

/// Adds an event to the frame being recorded, formatted in place (`journal_fmt(format_args!(..))`: no allocation).
pub fn journal_fmt(line: std::fmt::Arguments) {
    if journal_on() {
        use std::fmt::Write;
        let mut j = JOURNAL.lock().unwrap();
        let _ = j.0.write_fmt(line);
        j.0.push('\n');
        j.1 += 1;
    }
}

/// Closes the journal of presented frame `pn` (everything since the previous present).
pub fn rotate(pn: u64) {
    let mut j = JOURNAL.lock().unwrap();
    // The next frame writes into the oldest frame's string once it is dropped (its capacity kept).
    let mut spare = String::new();
    while j.2.len() >= journaled().max(1) {
        if let Some((_, s, _)) = j.2.pop_front() {
            spare = s;
        }
    }
    spare.clear();
    let cur = std::mem::replace(&mut j.0, spare);
    let n = std::mem::take(&mut j.1);
    j.2.push_back((pn, cur, n));
}

/// Asks for the history to be written at the next present.
pub fn request() {
    REQUESTED.store(true, Ordering::Release);
}

/// Whether the history is to be written at presented frame `pn` (taking a pending request).
pub fn due(pn: u64) -> bool {
    static AT: OnceLock<Option<u64>> = OnceLock::new();
    let at = *AT.get_or_init(|| crate::settings::get().dump.history_dump_at);
    REQUESTED.swap(false, Ordering::AcqRel) || at == Some(pn)
}

/// The capture directory for presented frame `pn`.
pub fn dir(pn: u64) -> String {
    let d = crate::profile::data_subdir("captures")
        .unwrap_or_else(|| std::env::temp_dir().join("nxport"))
        .join(format!("history_{pn}"));
    let _ = std::fs::create_dir_all(&d);
    d.display().to_string()
}

/// Writes the journal of the kept frames.
pub fn write_journal(dir: &str) {
    let _ = std::fs::write(format!("{dir}/journal.txt"), journal_text());
}

/// The journal of the kept frames, as write_journal writes it.
pub fn journal_text() -> String {
    let j = JOURNAL.lock().unwrap();
    let mut out = String::new();
    for (f, lines, n) in &j.2 {
        out.push_str(&format!("== frame {f} ({n} events)\n"));
        out.push_str(lines);
    }
    out
}

/// Writes frames (presented frame, width, height, RGB rows top first) as <frame>.ppm, oldest first, and logs them
/// ranked by single-frame outlier pixels (a pixel of frame t far from t-1 and t+1 while those agree; with a moving
/// camera every frame scores, so compare scores, not absolute values).
pub fn write_frames(dir: &str, frames: &mut [(u64, usize, usize, Vec<u8>)]) {
    frames.sort_by_key(|f| f.0);
    for (f, w, h, rgb) in frames.iter() {
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        out.extend_from_slice(rgb);
        let _ = std::fs::write(format!("{dir}/{f:06}.ppm"), out);
    }
    let mut scores: Vec<(usize, u64)> = Vec::new();
    for k in 1..frames.len().saturating_sub(1) {
        let (a, b, c) = (&frames[k - 1].3, &frames[k].3, &frames[k + 1].3);
        if a.len() != b.len() || b.len() != c.len() {
            continue;
        }
        let d = |x: &[u8], y: &[u8], i: usize| (0..3).map(|j| x[i + j].abs_diff(y[i + j])).max().unwrap();
        let n = (0..b.len() / 3)
            .filter(|p| {
                let i = p * 3;
                d(a, c, i) < 16 && d(b, a, i) > 40 && d(b, c, i) > 40
            })
            .count();
        scores.push((n, frames[k].0));
    }
    let mut sorted = scores.clone();
    sorted.sort_unstable();
    let median = sorted.get(sorted.len() / 2).map_or(0, |s| s.0);
    sorted.reverse();
    println!(
        "[history] single-frame outlier pixels: median {}, top: {}",
        median,
        sorted.iter().take(8).map(|(n, f)| format!("f{f} {n}")).collect::<Vec<_>>().join(", ")
    );
    if let (Some(first), Some(last)) = (frames.first(), frames.last()) {
        println!("[+] Frame history: wrote {} frames ({}..{}) and their journal to {dir}", frames.len(), first.0, last.0);
    }
}

/// Writes still running for the --history-dump-at capture (the frames and the pass dump), when --exit-on-dump ends the
/// run after them.
static EXIT_AFTER_WRITES: AtomicUsize = AtomicUsize::new(0);

/// The capture at presented frame `pn` starts `writes` background writes: with --exit-on-dump, the --history-dump-at
/// capture ends the run once they are done, unless a later --dump-frame is still to come.
pub fn writes_started(pn: u64, writes: usize) {
    let dump = &crate::settings::get().dump;
    if dump.exit_on_dump && dump.history_dump_at == Some(pn) && !dump.dump_frame.iter().any(|&f| f > pn) {
        EXIT_AFTER_WRITES.store(writes, Ordering::Release);
    }
}

/// A capture write finished (its thread's last step).
pub fn write_done() {
    if EXIT_AFTER_WRITES.load(Ordering::Acquire) > 0 && EXIT_AFTER_WRITES.fetch_sub(1, Ordering::AcqRel) == 1 {
        println!("[+] Frame history written, exiting on request (--exit-on-dump)");
        std::process::exit(0);
    }
}
