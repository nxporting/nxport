// HLE of nn::audio's AudioOut API: the SDK implementation talks to the audout service over IPC. Appended buffers are "played" back to back in real time at the
// output's sample rate and released when their samples would have finished; a queue that runs dry stops the clock, as
// on hardware. Kirby's movie player feeds its audio track through this and paces video against it. Outputs are 48 kHz
// PCM16, stereo or 5.1, as audout opens them; buffers are played (host::audio::push_audio_out, mixed with the audio
// renderer's output) at the output's volume.
//
// The AudioOut object is the game's; only its leading fields are written,
// and the queue lives here keyed by the object's address.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SAMPLE_FORMAT_PCM_INT16: i32 = 2;
const STATE_STARTED: i32 = 0;
const STATE_STOPPED: i32 = 1;

/// The leading fields of nn::audio::AudioOut.
#[repr(C)]
struct AudioOutHead {
    sample_rate: i32,
    channel_count: i32,
    sample_format: i32,
    state: i32,
    name: [u8; 256],
}

/// nn::audio::AudioOutBuffer.
#[repr(C)]
struct AudioOutBuffer {
    next: u64,
    buffer: u64,
    buffer_size: u64,
    size: u64,
    offset: u64,
}

struct Out {
    rate: u32,
    channels: u32,
    started: bool,
    /// Appended buffers with the time their last sample plays (None until started).
    queue: VecDeque<(usize, Option<Instant>, Duration, u64)>,
    /// Sample frames of the buffers that finished playing (GetAudioOutPlayedSampleCount).
    played: u64,
    released: VecDeque<usize>,
    /// When the last scheduled buffer finishes.
    tail: Option<Instant>,
    /// The SystemEvent signaled when buffers are released (OpenDefaultAudioOut with an event).
    event: Option<usize>,
    /// SetAudioOutVolume.
    volume: f32,
}

static OUTS: Mutex<Option<HashMap<usize, Out>>> = Mutex::new(None);

fn with<R>(o: *const AudioOutHead, f: impl FnOnce(&mut Out) -> R) -> Option<R> {
    let mut g = OUTS.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new)
        .get_mut(&(o as usize))
        .map(f)
}

impl Out {
    fn schedule(&mut self, now: Instant) {
        if !self.started {
            return;
        }
        for e in self.queue.iter_mut() {
            if e.1.is_none() {
                let start = self.tail.map_or(now, |t| t.max(now));
                let end = start + e.2;
                e.1 = Some(end);
                self.tail = Some(end);
            }
        }
    }
    fn retire(&mut self, now: Instant) {
        while let Some(&(b, Some(end), _, frames)) = self.queue.front() {
            if end > now {
                break;
            }
            self.queue.pop_front();
            self.released.push_back(b);
            self.played += frames;
        }
    }
}

unsafe extern "C" fn initialize_parameter(p: *mut i32) {
    *p = 48000;
    *(p.add(1) as *mut u16) = 2;
    *(p.add(1) as *mut u16).add(1) = 0;
}

// audout results (module 153).
const RESULT_UNSUPPORTED_SAMPLE_RATE: u32 = 153 | 3 << 9;
const RESULT_UNSUPPORTED_CHANNEL_CONFIGURATION: u32 = 153 | 10 << 9;

unsafe extern "C" fn open_default(o: *mut AudioOutHead, p: *const i32) -> u32 {
    // audout outputs 48 kHz PCM16 (a parameter of 0 takes it), 5.1 when asked for six channels, else stereo.
    let (want_rate, want_ch) = (*p, *(p.add(1) as *const u16));
    if want_rate != 0 && want_rate != 48000 {
        return RESULT_UNSUPPORTED_SAMPLE_RATE;
    }
    if !matches!(want_ch, 0 | 1 | 2 | 6) {
        return RESULT_UNSUPPORTED_CHANNEL_CONFIGURATION;
    }
    let rate = 48000;
    let ch = if want_ch == 6 { 6 } else { 2 };
    (*o).sample_rate = rate as i32;
    (*o).channel_count = ch as i32;
    (*o).sample_format = SAMPLE_FORMAT_PCM_INT16;
    (*o).state = STATE_STOPPED;
    let mut name = [0u8; 256];
    name[..10].copy_from_slice(b"DeviceOut\0");
    (*o).name = name;
    println!("[audout] OpenDefaultAudioOut({:p}): {} Hz x{}", o, rate, ch);
    let mut g = OUTS.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new).insert(
        o as usize,
        Out {
            rate,
            channels: ch,
            started: false,
            queue: VecDeque::new(),
            released: VecDeque::new(),
            played: 0,
            tail: None,
            event: None,
            volume: 1.0,
        },
    );
    0
}

/// OpenDefaultAudioOut(AudioOut*, SystemEvent*, const AudioOutParameter&): the event is signaled whenever played
/// buffers are released (by a thread that retires them on time; the service does the same).
unsafe extern "C" fn open_default_with_event(o: *mut AudioOutHead, event: *mut (), p: *const i32) -> u32 {
    let r = open_default(o, p);
    if r == 0 && !event.is_null() {
        crate::horizon::os::objects::hle_system_event_register(event as usize);
        with(o, |s| s.event = Some(event as usize));
        static RELEASER: std::sync::Once = std::sync::Once::new();
        RELEASER.call_once(|| {
            let _ = std::thread::Builder::new().name("audout-release".into()).spawn(|| loop {
                std::thread::sleep(Duration::from_millis(2));
                let mut signal = Vec::new();
                {
                    let mut g = OUTS.lock().unwrap_or_else(|e| e.into_inner());
                    let now = Instant::now();
                    for s in g.get_or_insert_with(HashMap::new).values_mut() {
                        if let Some(ev) = s.event {
                            s.retire(now);
                            if !s.released.is_empty() {
                                signal.push(ev);
                            }
                        }
                    }
                }
                for ev in signal {
                    crate::horizon::os::objects::hle_system_event_signal_addr(ev);
                }
            });
        });
    }
    r
}
/// ListAudioOuts(AudioOutInfo*, int): the one output, "DeviceOut" (AudioOutInfo is a 256-byte name).
unsafe extern "C" fn list(out: *mut [u8; 256], count: i32) -> i32 {
    if out.is_null() || count < 1 {
        return 0;
    }
    let mut name = [0u8; 256];
    name[..10].copy_from_slice(b"DeviceOut\0");
    *out = name;
    1
}

/// ListAudioIns(AudioInInfo*, int): no microphone.
unsafe extern "C" fn list_ins(_out: *mut u8, _count: i32) -> i32 {
    0
}

/// GetSampleByteSize(SampleFormat): PcmInt8 1, PcmInt16 2, PcmInt24 3, PcmInt32 4, PcmFloat 4; others 0.
unsafe extern "C" fn sample_byte_size(format: i32) -> usize {
    match format {
        1 => 1,
        2 => 2,
        3 => 3,
        4 | 5 => 4,
        _ => 0,
    }
}

unsafe extern "C" fn close(o: *mut AudioOutHead) {
    println!("[audout] CloseAudioOut({o:p})");
    let mut g = OUTS.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new).remove(&(o as usize));
}
unsafe extern "C" fn start(o: *mut AudioOutHead) -> u32 {
    println!("[audout] StartAudioOut({o:p})");
    (*o).state = STATE_STARTED;
    with(o, |s| {
        s.started = true;
        s.schedule(Instant::now());
    });
    0
}
unsafe extern "C" fn stop(o: *mut AudioOutHead) {
    println!("[audout] StopAudioOut({o:p})");
    (*o).state = STATE_STOPPED;
    with(o, |s| {
        // Stopping releases nothing by itself; unplayed buffers are rescheduled from the next start.
        let now = Instant::now();
        s.retire(now);
        s.started = false;
        s.tail = None;
        for e in s.queue.iter_mut() {
            e.1 = None;
        }
    });
}
unsafe extern "C" fn sample_rate(o: *const AudioOutHead) -> i32 {
    (*o).sample_rate
}
unsafe extern "C" fn channel_count(o: *const AudioOutHead) -> i32 {
    (*o).channel_count
}
unsafe extern "C" fn sample_format(o: *const AudioOutHead) -> i32 {
    (*o).sample_format
}
unsafe extern "C" fn state(o: *const AudioOutHead) -> i32 {
    (*o).state
}
unsafe extern "C" fn set_buffer_info(
    b: *mut AudioOutBuffer,
    buffer: u64,
    buffer_size: u64,
    data_size: u64,
) {
    (*b).next = 0;
    (*b).buffer = buffer;
    (*b).buffer_size = buffer_size;
    (*b).size = data_size;
    (*b).offset = 0;
}
unsafe extern "C" fn buffer_data(b: *const AudioOutBuffer) -> u64 {
    (*b).buffer
}
unsafe extern "C" fn buffer_buffer_size(b: *const AudioOutBuffer) -> u64 {
    (*b).buffer_size
}
unsafe extern "C" fn buffer_data_size(b: *const AudioOutBuffer) -> u64 {
    (*b).size
}
unsafe extern "C" fn append(o: *mut AudioOutHead, b: *mut AudioOutBuffer) -> bool {
    let size = (*b).size;
    // Sound: the buffer's PCM goes to the device mix (host_audio) now; the queue below keeps the release timing.
    if (*b).buffer >= 0x10000 {
        let pcm = std::slice::from_raw_parts(((*b).buffer + (*b).offset) as *const i16, (size / 2) as usize);
        let volume = with(o, |s| s.volume).unwrap_or(1.0);
        crate::host::audio::push_audio_out(pcm, (*o).channel_count.max(1) as usize, volume);
    }
    let sample_bytes = sample_byte_size((*o).sample_format).max(1) as u64;
    with(o, |s| {
        let frames = size / (sample_bytes * s.channels.max(1) as u64);
        let d = Duration::from_nanos(frames * 1_000_000_000 / s.rate.max(1) as u64);
        s.queue.push_back((b as usize, None, d, frames));
        s.schedule(Instant::now());
        true
    })
    .unwrap_or(false)
}
unsafe extern "C" fn get_released(o: *mut AudioOutHead) -> usize {
    with(o, |s| {
        s.retire(Instant::now());
        s.released.pop_front().unwrap_or(0)
    })
    .unwrap_or(0)
}
unsafe extern "C" fn contains(o: *const AudioOutHead, b: *const AudioOutBuffer) -> bool {
    with(o, |s| {
        s.queue.iter().any(|e| e.0 == b as usize) || s.released.contains(&(b as usize))
    })
    .unwrap_or(false)
}
unsafe extern "C" fn buffer_count(o: *const AudioOutHead) -> i32 {
    with(o, |s| {
        s.retire(Instant::now());
        s.queue.len() as i32
    })
    .unwrap_or(0)
}
unsafe extern "C" fn flush(o: *mut AudioOutHead) -> bool {
    with(o, |s| {
        while let Some((b, ..)) = s.queue.pop_front() {
            s.released.push_back(b);
        }
        s.tail = None;
        true
    })
    .unwrap_or(false)
}
/// GetAudioOutPlayedSampleCount: sample frames played since the output opened (whole buffers, as they finish).
/// FMOD (Cuphead) paces its mixer with it.
unsafe extern "C" fn played_sample_count(o: *const AudioOutHead) -> u64 {
    with(o, |s| {
        s.retire(Instant::now());
        s.played
    })
    .unwrap_or(0)
}
unsafe extern "C" fn set_volume(o: *mut AudioOutHead, v: f32) {
    with(o, |s| s.volume = v);
}
unsafe extern "C" fn get_volume(o: *const AudioOutHead) -> f32 {
    with(o, |s| s.volume).unwrap_or(1.0)
}

/// Mangled name -> HLE function (chained by horizon::sdk::lookup).
pub fn lookup(name: &str) -> Option<usize> {
    macro_rules! a {
        ($f:ident($($a:tt),*)) => {
            Some(crate::hle!($f($($a),*)) as usize)
        };
    }
    match name {
        "_ZN2nn5audio27InitializeAudioOutParameterEPNS0_17AudioOutParameterE" => {
            a!(initialize_parameter(_))
        }
        "_ZN2nn5audio19OpenDefaultAudioOutEPNS0_8AudioOutERKNS0_17AudioOutParameterE" => {
            a!(open_default(_, _))
        }
        "_ZN2nn5audio19OpenDefaultAudioOutEPNS0_8AudioOutEPNS_2os11SystemEventERKNS0_17AudioOutParameterE" => {
            a!(open_default_with_event(_, _, _))
        }
        "_ZN2nn5audio13CloseAudioOutEPNS0_8AudioOutE" => a!(close(_)),
        "_ZN2nn5audio13ListAudioOutsEPNS0_12AudioOutInfoEi" => a!(list(_, _)),
        "_ZN2nn5audio12ListAudioInsEPNS0_11AudioInInfoEi" => a!(list_ins(_, _)),
        "_ZN2nn5audio17GetSampleByteSizeENS0_12SampleFormatE" => a!(sample_byte_size(_)),
        "_ZN2nn5audio13StartAudioOutEPNS0_8AudioOutE" => a!(start(_)),
        "_ZN2nn5audio12StopAudioOutEPNS0_8AudioOutE" => a!(stop(_)),
        "_ZN2nn5audio21GetAudioOutSampleRateEPKNS0_8AudioOutE" => a!(sample_rate(_)),
        "_ZN2nn5audio23GetAudioOutChannelCountEPKNS0_8AudioOutE" => a!(channel_count(_)),
        "_ZN2nn5audio23GetAudioOutSampleFormatEPKNS0_8AudioOutE" => a!(sample_format(_)),
        "_ZN2nn5audio16GetAudioOutStateEPKNS0_8AudioOutE" => a!(state(_)),
        "_ZN2nn5audio21SetAudioOutBufferInfoEPNS0_14AudioOutBufferEPvmm" => a!(set_buffer_info(_, _, _, _)),
        "_ZN2nn5audio28GetAudioOutBufferDataPointerEPKNS0_14AudioOutBufferE" => a!(buffer_data(_)),
        "_ZN2nn5audio27GetAudioOutBufferBufferSizeEPKNS0_14AudioOutBufferE" => {
            a!(buffer_buffer_size(_))
        }
        "_ZN2nn5audio25GetAudioOutBufferDataSizeEPKNS0_14AudioOutBufferE" => a!(buffer_data_size(_)),
        "_ZN2nn5audio20AppendAudioOutBufferEPNS0_8AudioOutEPNS0_14AudioOutBufferE" => a!(append(_, _)),
        "_ZN2nn5audio25GetReleasedAudioOutBufferEPNS0_8AudioOutE" => a!(get_released(_)),
        "_ZN2nn5audio22ContainsAudioOutBufferEPKNS0_8AudioOutEPKNS0_14AudioOutBufferE" => {
            a!(contains(_, _))
        }
        "_ZN2nn5audio22GetAudioOutBufferCountEPKNS0_8AudioOutE" => a!(buffer_count(_)),
        "_ZN2nn5audio20FlushAudioOutBuffersEPNS0_8AudioOutE" => a!(flush(_)),
        "_ZN2nn5audio17SetAudioOutVolumeEPNS0_8AudioOutEf" => a!(set_volume(_, _)),
        "_ZN2nn5audio28GetAudioOutPlayedSampleCountEPKNS0_8AudioOutE" => a!(played_sample_count(_)),
        "_ZN2nn5audio17GetAudioOutVolumeEPKNS0_8AudioOutE" => a!(get_volume(_)),
        "_ZN2nn5audio15GetAudioOutNameEPKNS0_8AudioOutE" => a!(audio_out_name(_)),
        _ => None,
    }
}

/// nn::audio::GetAudioOutName(const AudioOut*): the name OpenDefaultAudioOut gave it ("DeviceOut").
unsafe extern "C" fn audio_out_name(o: *const AudioOutHead) -> *const u8 {
    if o.is_null() {
        std::ptr::null()
    } else {
        (*o).name.as_ptr()
    }
}
