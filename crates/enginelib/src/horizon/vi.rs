// nn::vi as the game calls it: displays and layers.

use std::ffi::CStr;
use std::sync::Mutex as StdMutex;
use crate::horizon::os::objects::*;

pub(crate) unsafe extern "C" fn initialize() -> i32 {
    println!("[+] HLE: nn::vi::Initialize() called");
    0
}

pub(crate) unsafe extern "C" fn open_default_display(out_display: *mut *mut usize) -> i32 {
    println!("[+] HLE: nn::vi::OpenDefaultDisplay called");
    if !out_display.is_null() {
        *out_display = &raw mut DUMMY_DISPLAY;
    }
    0
}

pub(crate) unsafe extern "C" fn create_layer(
    out_layer: *mut *mut usize,
    _display: *mut usize,
) -> i32 {
    println!("[+] HLE: nn::vi::CreateLayer called");
    if !out_layer.is_null() {
        *out_layer = &raw mut DUMMY_LAYER;
    }
    0
}

/// The layers are the engine's (CreateLayer): the presenter scales the game's image to the window whatever the mode.
pub(crate) unsafe extern "C" fn set_layer_scaling_mode(_layer: *mut usize, mode: i32) -> i32 {
    println!("[+] HLE: nn::vi::SetLayerScalingMode({mode})");
    0
}

pub(crate) unsafe extern "C" fn get_display_vsync_event(
    out_event: *mut u8,
    _display: *mut usize,
) -> i32 {
    println!("[+] HLE: nn::vi::GetDisplayVsyncEvent called");
    if !out_event.is_null() {
        // The vsync event is an auto-clear readable event signaled once per refresh (60Hz).
        // Register it in the SystemEvent table so Wait/TryWait work, and drive it from a pacer.
        let ev = hle_system_event_register(out_event as usize);
        nn_vi_start_vsync_pacer(out_event as usize, ev);
    }
    0
}

pub(crate) unsafe extern "C" fn get_native_window(
    out_window: *mut *mut usize,
    _layer: *mut usize,
) -> i32 {
    println!("[+] HLE: nn::vi::GetNativeWindow called");
    if !out_window.is_null() {
        *out_window = &raw mut DUMMY_WINDOW;
    }
    0
}
pub(crate) static mut DUMMY_DISPLAY: usize = 0x1000;

pub(crate) static mut DUMMY_LAYER: usize = 0x2000;

pub(crate) static mut DUMMY_WINDOW: usize = 0x3000;

/// The display's refresh period the vsync event follows: the console's 60 Hz, unless a setting raises the game's frame
/// rate above it (games that pace themselves by the vsync event, such as Unity's player, cannot go faster than it).
static VSYNC_PERIOD_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(16_666_667);

/// The vsync event's rate in Hz.
pub(crate) fn vsync_rate() -> u32 {
    (1_000_000_000 / VSYNC_PERIOD_NS.load(std::sync::atomic::Ordering::Relaxed).max(1)) as u32
}

/// Sets the vsync event's rate in Hz (60: the console's).
pub(crate) fn set_vsync_rate(hz: u32) {
    let ns = 1_000_000_000 / hz.max(1) as u64;
    if VSYNC_PERIOD_NS.swap(ns, std::sync::atomic::Ordering::Relaxed) != ns {
        println!("[+] Display: the vsync event at {hz} Hz");
    }
}

/// `wait` moved to the display's nearest refresh when the window shows frames on it: the console's vsync is its
/// screen's refresh, and games that pace by the vsync event (Unity's player) would otherwise drift against the refreshes
/// our presents land on (a 60 Hz game on a 120 Hz screen then misses every so many refreshes and shows 40 fps).
fn on_refresh(wait: std::time::Duration) -> std::time::Duration {
    #[cfg(nx_native)]
    if crate::gpu::metal::display_pacing() && crate::host::overlay::paces_to_refresh() {
        if let (Some(to_grid), Some(period)) = (crate::gpu::metal::display_pacing_wait(), crate::gpu::metal::display_period()) {
            if wait.as_secs_f64() >= 0.75 * period {
                let j = ((wait.as_secs_f64() - to_grid.as_secs_f64()) / period).round().max(0.0);
                return to_grid + std::time::Duration::from_secs_f64(j * period);
            }
        }
    }
    wait
}

/// Signals the vsync event registered at `addr` (with the others) once per vsync, from a pacer thread started the first time.
pub(crate) fn nn_vi_start_vsync_pacer(addr: usize, ev: std::sync::Arc<HleSystemEvent>) {
    static EVENTS: StdMutex<Vec<(usize, std::sync::Arc<HleSystemEvent>)>> = StdMutex::new(Vec::new());
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    {
        // A game asking again for an event object at the same address replaces it (registering made a new event there).
        let mut events = EVENTS.lock().unwrap();
        events.retain(|(a, _)| *a != addr);
        events.push((addr, ev));
    }
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("hle-vsync".into())
        .spawn(|| {
            PACER_RUNNING.store(true, std::sync::atomic::Ordering::Relaxed);
            let period = || std::time::Duration::from_nanos(VSYNC_PERIOD_NS.load(std::sync::atomic::Ordering::Relaxed));
            let mut next = std::time::Instant::now() + period();
            loop {
                let now = std::time::Instant::now();
                if next > now {
                    std::thread::sleep(on_refresh(next - now));
                }
                // The refreshes stay on one grid: a late wake-up skips the ones it missed (one signal stands for
                // them, as the auto-clear event would); a new rate takes over from the last refresh.
                let p = period();
                next += p;
                let now = std::time::Instant::now();
                if next <= now {
                    next += p * ((now - next).as_nanos() / p.as_nanos().max(1) + 1) as u32;
                }
                // The flip this vsync makes, before the game it wakes reads the frame history.
                frame_vsync(crate::platform::clock::ticks());
                for (_, e) in EVENTS.lock().unwrap().iter() {
                    hle_system_event_signal(e);
                }
            }
        })
        .expect("spawn vsync pacer");
}

pub(crate) static PRESENT_PACED: StdMutex<Vec<&'static str>> = StdMutex::new(Vec::new());

/// Light message queue receives on threads with this name return only after the next present (at most 20 ms later).
pub(crate) fn pace_to_present(thread_name: &'static str) {
    PRESENT_PACED.lock().unwrap().push(thread_name);
}

pub(crate) fn present_paced_wait() {
    thread_local! {
        static PACED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }
    let paced = PACED.with(|p| {
        if let Some(v) = p.get() {
            return v;
        }
        let v = (|| {
            let names = PRESENT_PACED.lock().unwrap();
            if names.is_empty() {
                return false;
            }
            // The name the game gave this thread (nn::os::SetThreadName), the same on every host; the host thread's own
            // name is set differently per platform.
            let p = unsafe { crate::horizon::os::get_thread_name_pointer(std::ptr::null()) };
            let name = if p.is_null() { &[][..] } else { unsafe { CStr::from_ptr(p) }.to_bytes() };
            names.iter().any(|n| n.as_bytes() == name)
        })();
        p.set(Some(v));
        v
    });
    if !paced {
        return;
    }
    let Some(g) = crate::gpu::try_backend() else { return };
    let f0 = g.presented_frames();
    let until = std::time::Instant::now() + std::time::Duration::from_millis(20);
    while g.presented_frames() == f0 && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_micros(200));
    }
}

/// nn::vi::CloseDisplay(Display*) / DestroyLayer(Layer*) / Finalize(): the display and its layer are the host window,
/// which stays for the run; nothing to release.
pub(crate) unsafe extern "C" fn release_noop() {}

// ---- frame history (nn::vi::GetLatestFrameNumber / ListFrameHistory) ----
// The console's compositor shows every frame the game queues, in order, one per refresh. Unreal's Switch renderer tracks
// its flips by this history (its viewport thread waits for each vsync, lists the history and takes the newest frame
// shown as the latest flip, which completes its frame-end fences); without it, it waits forever after its first frames.
// Here a queued frame is shown at the next vsync the pacer signals (FIFO, one per vsync), so the flips a game reads
// agree with the vsync events it waits on. Without a pacer (no game asked for the vsync event), frames are shown on the
// same rule from the vsync period when the history is read.

/// A frame of the history: (frame number, queue tick, shown tick or 0).
type FrameEntry = (u64, u64, u64);

struct FrameHistory {
    /// The newest frames, oldest first (at most FRAME_HISTORY).
    frames: std::collections::VecDeque<FrameEntry>,
    /// Frames queued so far (GetLatestFrameNumber).
    latest: u64,
}

const FRAME_HISTORY: usize = 8;

static FRAMES: StdMutex<FrameHistory> = StdMutex::new(FrameHistory { frames: std::collections::VecDeque::new(), latest: 0 });
static PACER_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The game queued a frame for presentation (nvnQueuePresentTexture).
pub(crate) fn frame_queued() {
    let mut h = FRAMES.lock().unwrap();
    h.latest += 1;
    let n = h.latest;
    h.frames.push_back((n, crate::platform::clock::ticks(), 0));
    while h.frames.len() > FRAME_HISTORY {
        h.frames.pop_front();
    }
}

/// A vsync: the oldest frame queued before it and not yet shown is shown now.
fn frame_vsync(now: u64) {
    let mut h = FRAMES.lock().unwrap();
    if let Some(f) = h.frames.iter_mut().find(|f| f.2 == 0 && f.1 <= now) {
        f.2 = now;
    }
}

/// Without the pacer: frames shown one per vsync period after being queued, in order, up to `now`.
fn frames_shown_by_period(h: &mut FrameHistory, now: u64) {
    let period = crate::platform::clock::ns_to_ticks(VSYNC_PERIOD_NS.load(std::sync::atomic::Ordering::Relaxed));
    let mut prev = 0u64;
    for f in h.frames.iter_mut() {
        if f.2 == 0 {
            let at = (f.1 + period).max(prev + period);
            if at > now {
                break;
            }
            f.2 = at;
        }
        prev = f.2;
    }
}

/// nn::vi::GetLatestFrameNumber(u64*, const Layer*): the frames queued so far.
/// Before the first frame was queued there is none: ResultNotReady (module 114, description 11).
pub(crate) unsafe extern "C" fn get_latest_frame_number(out: *mut u64, _layer: *const ()) -> u32 {
    const RESULT_NOT_READY: u32 = 114 | (11 << 9);
    let latest = FRAMES.lock().unwrap().latest;
    if latest == 0 {
        return RESULT_NOT_READY;
    }
    if !out.is_null() {
        *out = latest;
    }
    0
}

/// nn::vi::ListFrameHistory(FrameInfo*, int, const Layer*) -> int: the last 8 frames, newest first. FrameInfo is 40 bytes:
/// u64 status (2 shown, 1 queued), frame number, queue tick, then the shown tick twice (0 while queued). A null buffer
/// asks for the size: 8.
pub(crate) unsafe extern "C" fn list_frame_history(out: *mut u64, count: i32, _layer: *const ()) -> i32 {
    if out.is_null() || count <= 0 {
        return FRAME_HISTORY as i32;
    }
    let mut h = FRAMES.lock().unwrap();
    if !PACER_RUNNING.load(std::sync::atomic::Ordering::Relaxed) {
        frames_shown_by_period(&mut h, crate::platform::clock::ticks());
    }
    let mut k = 0usize;
    for &(n, queued, shown) in h.frames.iter().rev().take(count as usize) {
        let o = out.add(5 * k);
        o.write_unaligned(if shown != 0 { 2 } else { 1 });
        o.add(1).write_unaligned(n);
        o.add(2).write_unaligned(queued);
        o.add(3).write_unaligned(shown);
        o.add(4).write_unaligned(shown);
        k += 1;
    }
    k as i32
}

#[cfg(test)]
mod frame_history_tests {
    use super::*;

    #[test]
    fn fifo_one_per_vsync_newest_first() {
        for _ in 0..10 {
            frame_queued();
        }
        let now = crate::platform::clock::ticks();
        frame_vsync(now);
        frame_vsync(now);
        let mut out = [0u64; 5 * 8];
        assert_eq!(unsafe { list_frame_history(std::ptr::null_mut(), 0, std::ptr::null()) }, 8);
        PACER_RUNNING.store(true, std::sync::atomic::Ordering::Relaxed);
        let k = unsafe { list_frame_history(out.as_mut_ptr(), 8, std::ptr::null()) };
        assert_eq!(k, 8);
        // Newest first: frames 10..3; the two oldest kept (3, 4) were shown by the two vsyncs.
        assert_eq!((out[1], out[5 * 7 + 1]), (10, 3));
        assert_eq!((out[5 * 7], out[5 * 6], out[5 * 5]), (2, 2, 1));
        assert_eq!(out[0], 1);
        let mut latest = 0u64;
        unsafe { get_latest_frame_number(&mut latest, std::ptr::null()) };
        assert_eq!(latest, 10);
    }
}
