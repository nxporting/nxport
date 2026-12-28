// nn::audio as the game calls it: opening and running audio renderers, and the output device. The renderer lifecycle,
// work-buffer sizing and output-device queries all end in HIPC calls to the audio sysmodule, so the sdk module's code
// can't run here. The pure-CPU
// parts of nn::audio (config / mixer / voice bookkeeping, Set* / Get* / Acquire* / Add* on AudioRendererConfig) still
// run in the sdk module against the work buffers the game hands us; only the IPC edge is replaced.

use crate::horizon::os::objects::*;
use crate::horizon::call_log::*;
use crate::horizon::hle::*;

pub(crate) fn align_up(v: usize, a: usize) -> usize {
    (v + a - 1) & !(a - 1)
}

/// nn::audio::GetAudioRendererWorkBufferSize(const AudioRendererParameter&): the sdk module packs the parameter
/// into the service's configuration, asks IAudioRendererManager::GetWorkBufferSize and adds 0x1000 of its own.
pub(crate) unsafe extern "C" fn get_audio_renderer_work_buffer_size(param: *const u8) -> usize {
    record_hle_call("audio::get_audio_renderer_work_buffer_size");
    if param.is_null() {
        return 0;
    }
    let u = |off: usize| (param.add(off) as *const u32).read_unaligned() as u64;
    let config = RendererConfig {
        sample_count: u(0x04),
        mix_buffers: u(0x08),
        sub_mixes: u(0x0c),
        voices: u(0x10),
        sinks: u(0x14),
        effects: u(0x18),
        performance_frames: u(0x1c),
        splitters: u(0x24),
        splitter_destinations: u(0x28),
        revision: u(0x34) as u32,
    };
    renderer_work_buffer_size(&config) as usize + 0x1000
}

/// The parts of the renderer configuration the service's work-buffer size depends on.
pub(crate) struct RendererConfig {
    pub sample_count: u64,
    pub mix_buffers: u64,
    pub sub_mixes: u64,
    pub voices: u64,
    pub sinks: u64,
    pub effects: u64,
    pub performance_frames: u64,
    pub splitters: u64,
    pub splitter_destinations: u64,
    /// "REV0" plus the revision number in the top byte.
    pub revision: u32,
}

/// Renderer revision number, as the service reads it: unknown revisions count as 1.
fn renderer_revision(revision: u32) -> u32 {
    let n = revision.wrapping_sub(u32::from_le_bytes(*b"REV0")) >> 24;
    if n > 13 { 1 } else { n }
}

/// IAudioRendererManager::GetWorkBufferSize: the service's state for a renderer with this configuration, laid out
/// as Ryujinx's renderer lays it out.
pub(crate) fn renderer_work_buffer_size(c: &RendererConfig) -> u64 {
    const CHANNELS: u64 = 6;
    const WAVE_BUFFERS: u64 = 4;
    const TARGET_SAMPLES: u64 = 240;
    const VOICE_STATE: u64 = 0x200;
    const VOICE_CHANNEL_RESOURCE: u64 = 0xd0;
    const VOICE_UPDATE_STATE: u64 = 0xd8;
    const MIX_STATE: u64 = 0x940;
    const MEMORY_POOL_STATE: u64 = 0x20;
    const SPLITTER_STATE: u64 = 0x20;
    const BIQUAD_STATE: u64 = 0x20;
    let rev = renderer_revision(c.revision);
    let splitters = rev >= 2;
    let splitter_bug_fixed = rev >= 5;
    let splitter_biquads = rev >= 12;
    let up = |v: u64, a: u64| (v + a - 1) & !(a - 1);
    let take = |size: u64, elem: u64, count: u64, align: u64| up(size, align) + elem * count;

    let mixes = c.sub_mixes + 1;
    let mut size = 0;
    size = take(size, 4, c.sample_count * (CHANNELS + c.mix_buffers), 0x10);
    size = take(size, 4, TARGET_SAMPLES * (CHANNELS + c.mix_buffers) * (c.sinks + c.sub_mixes), 0x10);
    size = take(size, 4, up(c.mix_buffers, 0x40), 0x40);
    size = take(size, VOICE_STATE, c.voices, 0x10);
    size = take(size, 4, c.voices, 0x10);
    size = take(size, VOICE_CHANNEL_RESOURCE, c.voices, 0x10);
    size = take(size, VOICE_UPDATE_STATE, c.voices, 0x10);
    size = take(size, MIX_STATE, mixes, 0x10);
    size = take(size, 4, c.effects * mixes, 0x10);
    size = take(size, 4, mixes, 0x10);
    if splitters {
        let edge_matrix = up(mixes * mixes, 0x40);
        let node_states = mixes * mixes * 4 + 0xc * mixes + 2 * edge_matrix;
        size += up(node_states + edge_matrix, 0x10);
    }
    size = take(size, MEMORY_POOL_STATE, c.effects + c.voices * WAVE_BUFFERS, 0x10);
    if splitters {
        size = take(size, SPLITTER_STATE, c.splitters, 0x10);
        let destination = if splitter_biquads { 0x110 } else { 0xe0 };
        size = take(size, destination, c.splitter_destinations, 0x10);
        if splitter_bug_fixed {
            size = take(size, 4, c.splitter_destinations, 0x10);
        }
    }
    if splitter_biquads && c.splitters > 0 && c.splitter_destinations > 0 {
        size = take(size, BIQUAD_STATE, c.splitter_destinations * 4, 0x10);
    }
    size = take(size, VOICE_UPDATE_STATE, c.voices, 0x10);
    if c.performance_frames > 0 {
        // Header, entry and detail sizes of performance data format 2 (revision 5 on) or 1.
        let (header, entry, detail) = if rev >= 5 { (0x30, 0x18, 0x18) } else { (0x18, 0x10, 0x10) };
        let entries = c.voices + c.effects + c.sub_mixes + c.sinks + 1;
        let per_frame = entry * entries + detail * 100 + header;
        size += up(per_frame * (c.performance_frames + 1) + 0xc, 0x100);
    }
    up(size, 0x1000)
}

/// nn::audio::OpenAudioRenderer(AudioRendererHandle*, SystemEvent*, const AudioRendererParameter&, void*, size_t)
pub(crate) unsafe extern "C" fn open_audio_renderer(
    handle: *mut usize,
    event: *mut (),
    param: *const (),
    _work: *mut (),
    _work_size: usize,
) -> u32 {
    record_hle_call("audio::open_audio_renderer");
    if !param.is_null() {
        let p = param as *const u32;
        let (rate, count) = (*p as u64, *p.add(1) as u64);
        if rate > 0 && count > 0 {
            FRAME_PERIOD_NS.store(count * 1_000_000_000 / rate, std::sync::atomic::Ordering::SeqCst);
        }
    }
    if !event.is_null() {
        let ev = hle_system_event_register(event as usize);
        nn_audio_start_frame_pacer(ev);
    }
    if !handle.is_null() {
        *handle = crate::horizon::audio::renderer::open(param as *const u32);
        if crate::horizon::sdk::audio_handle_state() {
            *handle.add(1) = crate::horizon::audio::api::renderer_state(param as *const u32, event as u64);
        }
    }
    NN_AUDIO_RENDERER_STATE.store(1, std::sync::atomic::Ordering::SeqCst);
    println!("[+] HLE: nn::audio::OpenAudioRenderer -> audren service object");
    NN_RESULT_SUCCESS
}

/// The client state block SDK 20.5's OpenAudioRenderer puts in the handle's second word, filled
/// as it fills it: +0x08 / +0x0c / +0x10 sample rate, sample count and mix buffer count from the parameter; +0x14 1;
/// +0x18 the rendering time limit, 100 (%); +0x1c / +0x20 the parameter's words at +0x2c / +0x30; +0x24 the voice drop
/// parameter, 1.0; +0x00 the system event; the rest 0. Lives as long as the process (one renderer).
pub(crate) unsafe fn renderer_state(param: *const u32, event: u64) -> usize {
    let s: &'static mut [u32; 12] = Box::leak(Box::new([0u32; 12]));
    // +0x00: the system event (the five-argument OpenAudioRenderer stores it there after the four-argument one).
    s[0] = event as u32;
    s[1] = (event >> 32) as u32;
    let p = |i: usize| if param.is_null() { 0 } else { *param.add(i) };
    s[2] = p(0);
    s[3] = p(1);
    s[4] = p(2);
    s[5] = 1;
    s[6] = 100;
    s[7] = p(0x2c / 4);
    s[8] = p(0x30 / 4);
    s[9] = 1.0f32.to_bits();
    s.as_mut_ptr() as usize
}

pub(crate) unsafe extern "C" fn start_audio_renderer(_handle: usize) -> u32 {
    record_hle_call("audio::start_audio_renderer");
    FRAME_GRID_START_NS.store(crate::platform::clock::now_ns().max(1), std::sync::atomic::Ordering::SeqCst);
    NN_AUDIO_RENDERER_STATE.store(2, std::sync::atomic::Ordering::SeqCst);
    crate::horizon::audio::renderer::set_running(true);
    NN_RESULT_SUCCESS
}

pub(crate) unsafe extern "C" fn stop_audio_renderer(_handle: usize) {
    record_hle_call("audio::stop_audio_renderer");
    NN_AUDIO_RENDERER_STATE.store(1, std::sync::atomic::Ordering::SeqCst);
    FRAME_GRID_START_NS.store(0, std::sync::atomic::Ordering::SeqCst);
    crate::horizon::audio::renderer::set_running(false);
}

pub(crate) unsafe extern "C" fn close_audio_renderer(_handle: usize) {
    record_hle_call("audio::close_audio_renderer");
    NN_AUDIO_RENDERER_STATE.store(0, std::sync::atomic::Ordering::SeqCst);
    FRAME_GRID_START_NS.store(0, std::sync::atomic::Ordering::SeqCst);
}

// AudioDeviceName is `char name[256]`.
pub(crate) unsafe fn write_device_name(out: *mut u8) {
    let name = b"AudioStereoJackOutput\0";
    std::ptr::write_bytes(out, 0, 256);
    std::ptr::copy_nonoverlapping(name.as_ptr(), out, name.len());
}

pub(crate) unsafe extern "C" fn get_active_audio_output_device_name(out: *mut u8) {
    record_hle_call("audio::get_active_audio_output_device_name");
    if !out.is_null() {
        crate::horizon::audio::api::write_device_name(out);
    }
}

pub(crate) unsafe extern "C" fn list_audio_output_device_name(out: *mut u8, count: i32) -> i32 {
    record_hle_call("audio::list_audio_output_device_name");
    if out.is_null() || count < 1 {
        return 0;
    }
    crate::horizon::audio::api::write_device_name(out);
    1
}

pub(crate) unsafe extern "C" fn get_active_audio_device_channel_count_for_output() -> i32 {
    record_hle_call("audio::get_active_audio_device_channel_count_for_output");
    2
}

pub(crate) unsafe extern "C" fn set_audio_device_output_volume(_name: *const u8, _volume: f32) {
    record_hle_call("audio::set_audio_device_output_volume");
}

/// nn::audio::AcquireAudioDeviceNotificationForOutput(SystemEvent*) -> Result: the first call initializes the event
/// (auto-clear) and succeeds; later calls fail with ResultOperationFailed (153, 2) and leave their event alone. Signaled
/// on output-device changes (headphones plugged in, ...); never fires here (TODO: the docked/handheld switch).
pub(crate) unsafe extern "C" fn acquire_audio_device_notification_for_output(event: *mut ()) -> u32 {
    record_hle_call("audio::acquire_audio_device_notification_for_output");
    const RESULT_OPERATION_FAILED: u32 = 153 | (2 << 9);
    static ACQUIRED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ACQUIRED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return RESULT_OPERATION_FAILED;
    }
    if !event.is_null() {
        hle_system_event_register(event as usize);
    }
    0
}
pub(crate) static NN_AUDIO_RENDERER_STATE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Start of the running renderer's frame grid, in host nanoseconds (0 while stopped), and the frame period.
static FRAME_GRID_START_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static FRAME_PERIOD_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(5_000_000);

/// The renderer's system event is signalled once per rendered frame (sample count / sample rate), on a grid that
/// starts when the renderer starts. One thread paces every renderer the game opens; it signals the last one's event.
pub(crate) fn nn_audio_start_frame_pacer(ev: std::sync::Arc<HleSystemEvent>) {
    use std::sync::atomic::Ordering;
    static EVENT: std::sync::Mutex<Option<std::sync::Arc<HleSystemEvent>>> = std::sync::Mutex::new(None);
    *EVENT.lock().unwrap() = Some(ev);
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("hle-audren-pacer".into())
        .spawn(move || {
            let mut grid = 0u64;
            let mut frame = 0u64;
            loop {
                let start = FRAME_GRID_START_NS.load(Ordering::SeqCst);
                let period = FRAME_PERIOD_NS.load(Ordering::SeqCst).max(1);
                if start == 0 || NN_AUDIO_RENDERER_STATE.load(Ordering::SeqCst) != 2 {
                    std::thread::sleep(std::time::Duration::from_nanos(period));
                    continue;
                }
                if start != grid {
                    grid = start;
                    frame = 0;
                }
                frame += 1;
                let now = crate::platform::clock::now_ns();
                let due = grid + frame * period;
                if due > now {
                    std::thread::sleep(std::time::Duration::from_nanos(due - now));
                } else {
                    // Frames the host was too late for: one signal stands for them, as an autoclear event would.
                    frame = (now - grid) / period;
                }
                if FRAME_GRID_START_NS.load(Ordering::SeqCst) == grid {
                    let ev = EVENT.lock().unwrap().clone();
                    if let Some(ev) = ev {
                        hle_system_event_signal(&ev);
                    }
                }
            }
        })
        .expect("spawn audren pacer");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(v: [u64; 9], rev: u32) -> RendererConfig {
        RendererConfig {
            sample_count: v[0],
            mix_buffers: v[1],
            sub_mixes: v[2],
            voices: v[3],
            sinks: v[4],
            effects: v[5],
            performance_frames: v[6],
            splitters: v[7],
            splitter_destinations: v[8],
            revision: u32::from_le_bytes(*b"REV0").wrapping_add(rev << 24),
        }
    }

    #[test]
    fn work_buffer_size_matches_ryujinx() {
        let small = [240, 24, 8, 96, 4, 16, 0, 0, 0];
        let split = [240, 24, 8, 96, 4, 16, 1, 4, 16];
        let large = [240, 24, 8, 256, 2, 10, 4, 64, 256];
        let expect: [(u32, [u64; 3]); 6] = [
            (1, [0x80000, 0x81000, 0xab000]),
            (2, [0x80000, 0x82000, 0xba000]),
            (5, [0x80000, 0x83000, 0xbe000]),
            (11, [0x80000, 0x83000, 0xbe000]),
            (12, [0x80000, 0x84000, 0xc9000]),
            (13, [0x80000, 0x84000, 0xc9000]),
        ];
        for (rev, sizes) in expect {
            for (v, want) in [small, split, large].into_iter().zip(sizes) {
                assert_eq!(renderer_work_buffer_size(&config(v, rev)), want, "revision {rev}, {v:?}");
            }
        }
    }
}
