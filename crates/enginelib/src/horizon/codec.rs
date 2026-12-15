// nn::codec as the game calls it: the hardware Opus decoder.

use std::sync::Mutex as StdMutex;
use crate::horizon::call_log::*;
use super::hle::*;

pub(crate) unsafe extern "C" fn get_hardware_opus_decoder_work_buffer_size(
    rate: i32,
    channels: i32,
    flags: i32,
) -> usize {
    record_hle_call("codec::get_hardware_opus_decoder_work_buffer_size");
    match hwopus_work_buffer_size(rate, channels, flags) {
        Ok(size) => crate::horizon::audio::api::align_up(size, 0x1000),
        Err(result) => panic!("nn::codec::GetHardwareOpusDecoderWorkBufferSize({rate}, {channels}, {flags}): hwopus answers {result:#x}; the sdk module aborts on it"),
    }
}

/// GetHardwareOpusDecoderWorkBufferSize(sampleRate, channelCount): the overload without the stream count.
pub(crate) unsafe extern "C" fn get_hardware_opus_decoder_work_buffer_size2(
    rate: i32,
    channels: i32,
) -> usize {
    crate::horizon::codec::get_hardware_opus_decoder_work_buffer_size(rate, channels, 0)
}

pub(crate) unsafe extern "C" fn initialize_hardware_opus_decoder(
    dec: *mut (),
    rate: i32,
    channels: i32,
    _work: *mut (),
    _work_size: usize,
    _extra: i32,
) -> u32 {
    record_hle_call("codec::initialize_hardware_opus_decoder");
    if let Err(result) = hwopus_work_buffer_size(rate, channels, 0) {
        return result;
    }
    if !dec.is_null() {
        std::ptr::write(
            dec as *mut OpusDecoderType,
            OpusDecoderType {
                handle: &raw const OPUS_HANDLE as usize,
                buffer: _work as usize,
                size: _work_size,
                sample_rate: rate,
                channel_count: channels,
                perf: 0,
                reset_requested: false,
            },
        );
    }

    if let (Some(init_sym), Some(size_sym)) = (
        crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec21InitializeOpusDecoderEPNS0_15OpusDecoderTypeEiiPvm"),
        crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec28GetOpusDecoderWorkBufferSizeEii"),
    ) {
        let work_size = crate::guest::call(size_sym, &[rate as u64, channels as u64]) as usize;
        let soft = SoftDecoder::new(work_size, false);
        let (obj, work) = (soft.object(), soft.work());
        SOFT_OPUS_MAP.lock().unwrap().get_or_insert_with(std::collections::HashMap::new).insert(dec as usize, soft);
        let res = crate::guest::call(init_sym, &[obj as u64, rate as u64, channels as u64, work as u64, work_size as u64]) as u32;
        let mut t = HLE_OPUS_DECODERS.lock().unwrap();
        t.retain(|(a, _, _)| *a != dec as usize);
        t.push((dec as usize, rate, channels));
        return res;
    }

    crate::horizon::audio::opus::destroy(dec as usize); // re-initialized: a fresh libopus decoder on the next decode
    let mut t = HLE_OPUS_DECODERS.lock().unwrap();
    t.retain(|(a, _, _)| *a != dec as usize);
    t.push((dec as usize, rate, channels));
    NN_RESULT_SUCCESS
}

/// nn::codec::HardwareOpusDecoder::Finalize(this): the class holds its HardwareOpusDecoderType at this+8 (its other
/// methods are short thunks onto the C API with this+8 and run natively).
pub(crate) unsafe extern "C" fn hardware_opus_decoder_finalize(this: *mut u8) {
    crate::horizon::codec::finalize_hardware_opus_decoder(this.add(8) as *mut ());
}

pub(crate) unsafe extern "C" fn hardware_opus_decoder_ctor(this: *mut u8, _option: i32) {
    if let Some(ctor) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec11OpusDecoderC1Ev") {
        crate::guest::call(ctor, &[this as u64]);
    }
}

pub(crate) unsafe extern "C" fn finalize_hardware_opus_decoder(dec: *mut ()) {
    record_hle_call("codec::finalize_hardware_opus_decoder");
    let mut map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(map) = map_guard.as_mut() {
        if let Some(soft) = map.remove(&(dec as usize)) {
            if let Some(fini_sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec19FinalizeOpusDecoderEPNS0_15OpusDecoderTypeE") {
                crate::guest::call(fini_sym, &[soft.object() as u64]);
            }
        }
    }
    crate::horizon::audio::opus::destroy(dec as usize);
    HLE_OPUS_DECODERS
        .lock()
        .unwrap()
        .retain(|(a, _, _)| *a != dec as usize);
    if !dec.is_null() {
        std::ptr::write_bytes(dec as *mut OpusDecoderType, 0, 1);
    }
}

pub(crate) unsafe extern "C" fn get_hardware_opus_decoder_sample_rate(dec: *const ()) -> i32 {
    record_hle_call("codec::get_hardware_opus_decoder_sample_rate");
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec24GetOpusDecoderSampleRateEPKNS0_15OpusDecoderTypeE") {
            return crate::guest::call(sym, &[soft_buf as u64]) as i32;
        }
    }
    hle_opus_decoder(dec as usize).map(|(r, _)| r).unwrap_or(0)
}

pub(crate) unsafe extern "C" fn get_hardware_opus_decoder_channel_count(dec: *const ()) -> i32 {
    record_hle_call("codec::get_hardware_opus_decoder_channel_count");
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec26GetOpusDecoderChannelCountEPKNS0_15OpusDecoderTypeE") {
            return crate::guest::call(sym, &[soft_buf as u64]) as i32;
        }
    }
    hle_opus_decoder(dec as usize).map(|(_, c)| c).unwrap_or(0)
}

pub(crate) unsafe extern "C" fn reset_hardware_opus_decoder(dec: *mut ()) {
    record_hle_call("codec::reset_hardware_opus_decoder");
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec16ResetOpusDecoderEPNS0_15OpusDecoderTypeE") {
            crate::guest::call(sym, &[soft_buf as u64]);
            return;
        }
    }
    crate::horizon::audio::opus::reset(dec as usize);
}

/// nn::codec::DecodeOpusInterleavedWithHardware(type*, size_t* outConsumed, int* outSamples,
///     int16_t* outBuf, size_t outBufSize, const void* in, size_t inSize)
/// Input is Switch hwopus framing: BE u32 packet size, BE u32 final range, then the Opus packet.
pub(crate) unsafe extern "C" fn decode_opus_interleaved_with_hardware(
    dec: *mut (),
    out_consumed: *mut usize,
    out_samples: *mut i32,
    out_buf: *mut i16,
    out_buf_size: usize,
    input: *const u8,
    input_size: usize,
) -> u32 {
    record_hle_call("codec::decode_opus_interleaved_with_hardware");
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).filter(|d| !d.multi_stream).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec21DecodeOpusInterleavedEPNS0_15OpusDecoderTypeEPmPiPsmPKvm") {
            return crate::guest::call(sym, &[soft_buf as u64, out_consumed as u64, out_samples as u64, out_buf as u64, out_buf_size as u64, input as u64, input_size as u64]) as u32;
        }
    }
    drop(map_guard);

    hwopus_decode(dec as usize, out_consumed, out_samples, out_buf, out_buf_size, input, input_size)
}

/// IHardwareOpusDecoder::DecodeInterleaved on our own decoders (horizon/audio/opus.rs), with hwopus's checks and results.
unsafe fn hwopus_decode(
    dec: usize,
    out_consumed: *mut usize,
    out_samples: *mut i32,
    out_buf: *mut i16,
    out_buf_size: usize,
    input: *const u8,
    input_size: usize,
) -> u32 {
    let Some((rate, channels)) = hle_opus_decoder(dec) else {
        return RESULT_OPUS_BAD_ARG;
    };
    if input.is_null() || input_size < 8 {
        return RESULT_INVALID_LENGTH;
    }
    let inp = std::slice::from_raw_parts(input, input_size);
    let pkt_size = u32::from_be_bytes([inp[0], inp[1], inp[2], inp[3]]) as usize;
    if 8 + pkt_size > input_size {
        return RESULT_INVALID_LENGTH;
    }
    let packet = &inp[8..8 + pkt_size];
    if packet.is_empty() {
        return RESULT_OPUS_BAD_ARG;
    }
    let frame_bytes = channels.max(1) as usize * 2;
    if opus_packet_samples(packet, rate) * frame_bytes > out_buf_size || out_buf.is_null() {
        return RESULT_INVALID_LENGTH;
    }
    let samples = match crate::horizon::audio::opus::decode(dec, rate, channels, packet, out_buf, out_buf_size / frame_bytes) {
        Ok(n) => n,
        Err(e) => {
            static REPORTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if REPORTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 5 {
                println!("[!] hwopus: decoding a {}-byte packet: {e:?}", packet.len());
            }
            return match e {
                crate::horizon::audio::opus::OpusError::InvalidPacket => RESULT_OPUS_INVALID_PACKET,
                crate::horizon::audio::opus::OpusError::InvalidArgument(_) => RESULT_OPUS_BAD_ARG,
                _ => RESULT_INVALID_LENGTH,
            };
        }
    };
    if !out_consumed.is_null() {
        *out_consumed = 8 + pkt_size;
    }
    if !out_samples.is_null() {
        *out_samples = samples as i32;
    }
    NN_RESULT_SUCCESS
}

// ── nn::codec HardwareOpusMultiStreamDecoder ────────────────────────────────
pub(crate) unsafe extern "C" fn hardware_opus_multi_stream_decoder_ctor(this: *mut u8, _option: i32) {
    if let Some(ctor) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec22OpusMultiStreamDecoderC1Ev") {
        crate::guest::call(ctor, &[this as u64]);
    }
}

pub(crate) unsafe extern "C" fn get_hardware_opus_multi_stream_decoder_work_buffer_size(
    rate: i32,
    channels: i32,
    streams: i32,
    stereo: i32,
) -> usize {
    crate::horizon::codec::get_hardware_opus_multi_stream_decoder_work_buffer_size5(rate, channels, streams, stereo, 0)
}

pub(crate) unsafe extern "C" fn get_hardware_opus_multi_stream_decoder_work_buffer_size5(
    rate: i32,
    channels: i32,
    streams: i32,
    stereo: i32,
    flags: i32,
) -> usize {
    record_hle_call("codec::get_hardware_opus_multi_stream_decoder_work_buffer_size");
    match hwopus_multi_stream_work_buffer_size(rate, channels, streams, stereo, flags) {
        Ok(size) => crate::horizon::audio::api::align_up(size, 0x1000),
        Err(result) => panic!("nn::codec::GetHardwareOpusMultiStreamDecoderWorkBufferSize({rate}, {channels}, {streams}, {stereo}, {flags}): hwopus answers {result:#x}; the sdk module aborts on it"),
    }
}

// hwopus results (module 111).
const RESULT_INVALID_LENGTH: u32 = 111 | 3 << 9;
const RESULT_OPUS_BAD_ARG: u32 = 111 | 130 << 9;
const RESULT_OPUS_INVALID_PACKET: u32 = 111 | 133 << 9;
const RESULT_INVALID_NUMBER_OF_STREAMS: u32 = 111 | 1000 << 9;
const RESULT_INVALID_SAMPLE_RATE: u32 = 111 | 1001 << 9;
const RESULT_INVALID_CHANNEL_COUNT: u32 = 111 | 1002 << 9;

/// hwopus's decoder state: Opus decoder, SILK and CELT state sizes of its libopus build.
fn hwopus_decoder_size(channels: usize) -> usize {
    let alloc = channels * 0x800 + 0x4800;
    let celt = (0x2030 + 120 * 4) * channels + 21 * 16 + 0x54;
    (alloc | 0x50) + 0x2160 + celt
}

/// Output frame space: 20 ms (120 ms with the large-frame flag, bit 0) of samples at the decoder's rate.
fn hwopus_frame_size(rate: i32, channels: usize, flags: i32) -> usize {
    let mono_48k = if flags & 1 != 0 { 5760 } else { 1920 };
    let ratio = 48000 / rate as usize;
    crate::horizon::audio::api::align_up(channels * mono_48k / ratio, 64)
}

fn hwopus_rate_ok(rate: i32) -> bool {
    matches!(rate, 8000 | 12000 | 16000 | 24000 | 48000)
}

/// IHardwareOpusDecoderManager::GetWorkBufferSize(Ex).
pub(crate) fn hwopus_work_buffer_size(rate: i32, channels: i32, flags: i32) -> Result<usize, u32> {
    if !(1..=2).contains(&channels) {
        return Err(RESULT_INVALID_CHANNEL_COUNT);
    }
    if !hwopus_rate_ok(rate) {
        return Err(RESULT_INVALID_SAMPLE_RATE);
    }
    let channels = channels as usize;
    Ok(hwopus_decoder_size(channels) + 1536 + hwopus_frame_size(rate, channels, flags))
}

/// IHardwareOpusDecoderManager::GetWorkBufferSizeForMultiStream(Ex).
pub(crate) fn hwopus_multi_stream_work_buffer_size(
    rate: i32,
    channels: i32,
    streams: i32,
    stereo: i32,
    flags: i32,
) -> Result<usize, u32> {
    if !(1..=255).contains(&channels) {
        return Err(RESULT_INVALID_CHANNEL_COUNT);
    }
    if !hwopus_rate_ok(rate) {
        return Err(RESULT_INVALID_SAMPLE_RATE);
    }
    if streams < 1 || stereo < 0 || stereo > streams || streams + stereo > channels {
        // hwopus reports a bad stream split with the sample-rate result.
        return Err(RESULT_INVALID_SAMPLE_RATE);
    }
    let (streams, stereo) = (streams as usize, stereo as usize);
    let mono = crate::horizon::audio::api::align_up(hwopus_decoder_size(1) - (0x800 + 0x4800), 4);
    let coupled = crate::horizon::audio::api::align_up(hwopus_decoder_size(2) - (2 * 0x800 + 0x4800), 4);
    let decoder = mono * (streams - stereo) + coupled * stereo + 0xb920;
    let stream_space = crate::horizon::audio::api::align_up(streams * 1500, 64);
    Ok(decoder + stream_space + hwopus_frame_size(rate, channels as usize, flags))
}

pub(crate) unsafe extern "C" fn initialize_hardware_opus_multi_stream_decoder(
    dec: *mut (),
    rate: i32,
    channels: i32,
    streams: i32,
    stereo: i32,
    mapping: *const u8,
    work: *mut (),
    work_size: usize,
    _option: i32,
) -> u32 {
    record_hle_call("codec::initialize_hardware_opus_multi_stream_decoder");
    if let Err(result) = hwopus_multi_stream_work_buffer_size(rate, channels, streams, stereo, 0) {
        return result;
    }
    if streams + stereo > 255 || mapping.is_null() {
        return RESULT_INVALID_NUMBER_OF_STREAMS;
    }
    if !dec.is_null() {
        std::ptr::write(
            dec as *mut MultiStreamDecoderType,
            MultiStreamDecoderType {
                handle: &raw const OPUS_HANDLE as usize,
                buffer: work as usize,
                size: work_size,
                sample_rate: rate,
                channel_count: channels,
                total_stream_count: streams,
                stereo_stream_count: stereo,
                perf: 0,
                reset_requested: false,
            },
        );
    }
    {
        let mut t = HLE_OPUS_DECODERS.lock().unwrap();
        t.retain(|(a, _, _)| *a != dec as usize);
        t.push((dec as usize, rate, channels));
    }
    if let (Some(init_sym), Some(size_sym)) = (
        crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec32InitializeOpusMultiStreamDecoderEPNS0_26OpusMultiStreamDecoderTypeEiiiiPKhPvm"),
        crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec39GetOpusMultiStreamDecoderWorkBufferSizeEiiii"),
    ) {
        let soft_size = crate::guest::call(size_sym, &[rate as u64, channels as u64, streams as u64, stereo as u64]) as usize;
        let soft = SoftDecoder::new(soft_size, true);
        let (obj, soft_work) = (soft.object(), soft.work());
        SOFT_OPUS_MAP.lock().unwrap().get_or_insert_with(std::collections::HashMap::new).insert(dec as usize, soft);
        return crate::guest::call(init_sym, &[obj as u64, rate as u64, channels as u64, streams as u64, stereo as u64, mapping as u64, soft_work as u64, soft_size as u64]) as u32;
    }
    let mapping = std::slice::from_raw_parts(mapping, channels as usize);
    match crate::horizon::audio::opus::create_multi_stream(dec as usize, rate, channels, streams, stereo, mapping) {
        Ok(()) => NN_RESULT_SUCCESS,
        Err(_) => RESULT_OPUS_BAD_ARG,
    }
}

pub(crate) unsafe extern "C" fn finalize_hardware_opus_multi_stream_decoder(dec: *mut ()) {
    record_hle_call("codec::finalize_hardware_opus_multi_stream_decoder");
    let mut map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(map) = map_guard.as_mut() {
        if let Some(soft) = map.remove(&(dec as usize)) {
            if let Some(fini_sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec30FinalizeOpusMultiStreamDecoderEPNS0_26OpusMultiStreamDecoderTypeE") {
                crate::guest::call(fini_sym, &[soft.object() as u64]);
            }
        }
    }
    drop(map_guard);
    crate::horizon::audio::opus::destroy(dec as usize);
    HLE_OPUS_DECODERS.lock().unwrap().retain(|(a, _, _)| *a != dec as usize);
    if !dec.is_null() {
        std::ptr::write_bytes(dec as *mut MultiStreamDecoderType, 0, 1);
    }
}

pub(crate) unsafe extern "C" fn get_hardware_opus_multi_stream_decoder_sample_rate(dec: *const ()) -> i32 {
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec35GetOpusMultiStreamDecoderSampleRateEPKNS0_26OpusMultiStreamDecoderTypeE") {
            return crate::guest::call(sym, &[soft_buf as u64]) as i32;
        }
    }
    drop(map_guard);
    (*(dec as *const MultiStreamDecoderType)).sample_rate
}

pub(crate) unsafe extern "C" fn get_hardware_opus_multi_stream_decoder_channel_count(dec: *const ()) -> i32 {
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec37GetOpusMultiStreamDecoderChannelCountEPKNS0_26OpusMultiStreamDecoderTypeE") {
            return crate::guest::call(sym, &[soft_buf as u64]) as i32;
        }
    }
    drop(map_guard);
    (*(dec as *const MultiStreamDecoderType)).channel_count
}

pub(crate) unsafe extern "C" fn get_hardware_opus_multi_stream_decoder_total_stream_count(dec: *const ()) -> i32 {
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec41GetOpusMultiStreamDecoderTotalStreamCountEPKNS0_26OpusMultiStreamDecoderTypeE") {
            return crate::guest::call(sym, &[soft_buf as u64]) as i32;
        }
    }
    drop(map_guard);
    (*(dec as *const MultiStreamDecoderType)).total_stream_count
}

pub(crate) unsafe extern "C" fn get_hardware_opus_multi_stream_decoder_stereo_stream_count(dec: *const ()) -> i32 {
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec42GetOpusMultiStreamDecoderStereoStreamCountEPKNS0_26OpusMultiStreamDecoderTypeE") {
            return crate::guest::call(sym, &[soft_buf as u64]) as i32;
        }
    }
    drop(map_guard);
    (*(dec as *const MultiStreamDecoderType)).stereo_stream_count
}

pub(crate) unsafe extern "C" fn reset_hardware_opus_multi_stream_decoder(dec: *mut ()) {
    record_hle_call("codec::reset_hardware_opus_multi_stream_decoder");
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec27ResetOpusMultiStreamDecoderEPNS0_26OpusMultiStreamDecoderTypeE") {
            crate::guest::call(sym, &[soft_buf as u64]);
        }
    }
    drop(map_guard);
    crate::horizon::audio::opus::reset(dec as usize);
}

pub(crate) unsafe extern "C" fn decode_opus_multi_stream_interleaved_with_hardware(
    dec: *mut (),
    out_consumed: *mut usize,
    out_samples: *mut i32,
    out_buf: *mut i16,
    out_buf_size: usize,
    input: *const u8,
    input_size: usize,
) -> u32 {
    record_hle_call("codec::decode_opus_multi_stream_interleaved_with_hardware");
    let map_guard = SOFT_OPUS_MAP.lock().unwrap();
    if let Some(soft_buf) = map_guard.as_ref().and_then(|m| m.get(&(dec as usize))).map(SoftDecoder::object) {
        if let Some(sym) = crate::guest::sdk_loader::sdk_symbol("_ZN2nn5codec32DecodeOpusMultiStreamInterleavedEPNS0_26OpusMultiStreamDecoderTypeEPmPiPsmPKvm") {
            return crate::guest::call(sym, &[soft_buf as u64, out_consumed as u64, out_samples as u64, out_buf as u64, out_buf_size as u64, input as u64, input_size as u64]) as u32;
        }
    }
    drop(map_guard);
    hwopus_decode(dec as usize, out_consumed, out_samples, out_buf, out_buf_size, input, input_size)
}

pub(crate) unsafe extern "C" fn get_hardware_opus_multi_stream_decoder_processing_time(_dec: *const ()) -> i64 {
    0
}
// ── nn::codec hardware Opus decoder (IPC to hwopus) ─────────────────────────
// As with audren, the decoder object lives in another sysmodule, so every
// entry point that touches it is HLE. Per-decoder state (sample rate, channels)
// is kept in a side table keyed by address and the getters are HLE too. Decoding goes through
// the SDK's software Opus decoder (zero external dependencies), falling back to libopus
// (horizon/audio/opus.rs), or silence with correct accounting;
// nn::codec::GetOpusPacketSize is pure CPU and stays in the sdk module.
pub(crate) static HLE_OPUS_DECODERS: StdMutex<Vec<(usize, i32, i32)>> = StdMutex::new(Vec::new()); // (addr, rate, channels)

// The SDK's own Opus functions are guest code: they run through guest::call (natively a call, lifted through the guest
// library), never as host function pointers.
/// Guest decoder address -> the SDK software decoder standing in for it.
pub(crate) static SOFT_OPUS_MAP: StdMutex<Option<std::collections::HashMap<usize, SoftDecoder>>> = StdMutex::new(None);

/// An SDK software decoder (OpusDecoderType / OpusMultiStreamDecoderType, at most 512 bytes) and the work buffer
/// it asked for. The game's own work buffer is sized for hwopus and stays untouched, as on the console.
pub(crate) struct SoftDecoder {
    object: Box<[u64; 64]>,
    work: Box<[u64]>,
    pub(crate) multi_stream: bool,
}

impl SoftDecoder {
    fn new(work_size: usize, multi_stream: bool) -> Self {
        Self { object: Box::new([0; 64]), work: vec![0u64; work_size.div_ceil(8)].into_boxed_slice(), multi_stream }
    }
    pub(crate) fn object(&self) -> usize {
        self.object.as_ptr() as usize
    }
    fn work(&self) -> usize {
        self.work.as_ptr() as usize
    }
}

/// Stand-in for the decoder's service object (HardwareOpusDecoderType::_handle): code that releases it calls
/// through its vtable, so every entry is a no-op.
pub(crate) unsafe extern "C" fn opus_handle_noop() -> u32 {
    0
}

pub(crate) static OPUS_HANDLE_VTABLE: [unsafe extern "C" fn() -> u32; 16] = [opus_handle_noop; 16];

/// The decoder handle: an object whose first word is OPUS_HANDLE_VTABLE.
static OPUS_HANDLE: &[unsafe extern "C" fn() -> u32; 16] = &OPUS_HANDLE_VTABLE;

/// HardwareOpusDecoderType: _handle, _buffer, _size, _sampleRate, _channelCount,
/// _perf, _isResetRequested. Inline getters read these fields.
#[repr(C)]
pub(crate) struct OpusDecoderType {
    pub(crate) handle: usize,
    pub(crate) buffer: usize,
    pub(crate) size: usize,
    pub(crate) sample_rate: i32,
    pub(crate) channel_count: i32,
    pub(crate) perf: i64,
    pub(crate) reset_requested: bool,
}

/// HardwareOpusMultiStreamDecoderType: HardwareOpusDecoderType's fields with the stream counts after the channel count.
#[repr(C)]
pub(crate) struct MultiStreamDecoderType {
    pub(crate) handle: usize,
    pub(crate) buffer: usize,
    pub(crate) size: usize,
    pub(crate) sample_rate: i32,
    pub(crate) channel_count: i32,
    pub(crate) total_stream_count: i32,
    pub(crate) stereo_stream_count: i32,
    pub(crate) perf: i64,
    pub(crate) reset_requested: bool,
}

pub(crate) fn hle_opus_decoder(dec: usize) -> Option<(i32, i32)> {
    HLE_OPUS_DECODERS
        .lock()
        .unwrap()
        .iter()
        .find(|(a, _, _)| *a == dec)
        .map(|(_, r, c)| (*r, *c))
}

/// Samples per channel in one Opus packet at `rate`, from the TOC byte (RFC 6716 §3.1).
pub(crate) fn opus_packet_samples(pkt: &[u8], rate: i32) -> usize {
    let Some(&toc) = pkt.first() else { return 0 };
    let cfg = toc >> 3;
    let frame_us: u32 = match cfg {
        0..=11 => [10_000, 20_000, 40_000, 60_000][(cfg & 3) as usize],
        12..=15 => [10_000, 20_000][(cfg & 1) as usize],
        _ => [2_500, 5_000, 10_000, 20_000][(cfg & 3) as usize],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => pkt.get(1).map(|b| (b & 0x3f) as u32).unwrap_or(0),
    };
    (frame_us as u64 * frames as u64 * rate.max(0) as u64 / 1_000_000) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hwopus_work_buffer_sizes() {
        // Decoder state (Opus 0x5850 / 0x5050, SILK 0x2160, CELT 17860 / 9140) + 1536 + the 20 ms frame.
        assert_eq!(hwopus_work_buffer_size(48000, 2, 0), Ok(22608 + 8544 + 17860 + 1536 + 3840));
        assert_eq!(hwopus_work_buffer_size(48000, 1, 0), Ok(20560 + 8544 + 9140 + 1536 + 1920));
        assert_eq!(hwopus_work_buffer_size(24000, 2, 1), Ok(22608 + 8544 + 17860 + 1536 + 5760));
        assert_eq!(hwopus_work_buffer_size(44100, 2, 0), Err(RESULT_INVALID_SAMPLE_RATE));
        assert_eq!(hwopus_work_buffer_size(48000, 3, 0), Err(RESULT_INVALID_CHANNEL_COUNT));
        // Two stereo streams of four channels: per-stream state without the Opus allocation, plus 0xb920.
        let coupled = 0x50 + 8544 + 17860;
        assert_eq!(hwopus_multi_stream_work_buffer_size(48000, 4, 2, 2, 0), Ok(coupled * 2 + 0xb920 + 3008 + 7680));
        assert_eq!(hwopus_multi_stream_work_buffer_size(48000, 2, 2, 1, 0), Err(RESULT_INVALID_SAMPLE_RATE));
    }
}
