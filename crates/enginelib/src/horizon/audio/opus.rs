// Opus decoding for the HLE'd hardware Opus decoders (horizon/codec.rs, nn::codec::DecodeOpusInterleavedWithHardware and
// its multistream form) where the sdk module has no software decoder of its own to run them on. TotK streams its music
// and ambience as Opus and mixes them on the CPU.
//
// One decoder per guest decoder object (keyed by its address): single-stream ones made on first use with the guest's
// sample rate and channel count, multistream ones at initialization; reset and destroyed with the guest object.

use std::collections::HashMap;
use std::sync::Mutex;

pub use opus_decoder::OpusError;
use opus_decoder::{OpusDecoder, OpusMultistreamDecoder};

enum Decoder {
    Single(OpusDecoder),
    Multi(OpusMultistreamDecoder),
}

/// Guest decoder address -> decoder.
static DECODERS: Mutex<Option<HashMap<usize, Decoder>>> = Mutex::new(None);

/// Creates the multistream decoder for a guest HardwareOpusMultiStreamDecoderType.
pub fn create_multi_stream(
    guest: usize,
    rate: i32,
    channels: i32,
    streams: i32,
    stereo: i32,
    mapping: &[u8],
) -> Result<(), OpusError> {
    let d = OpusMultistreamDecoder::new(rate as u32, channels as usize, streams as usize, stereo as usize, mapping)?;
    DECODERS.lock().unwrap().get_or_insert_with(HashMap::new).insert(guest, Decoder::Multi(d));
    Ok(())
}

/// Decodes one packet into interleaved 16-bit samples; returns samples per channel. A single-stream decoder is made on
/// first use with the guest's sample rate and channel count; a multistream one must have been created.
///
/// # Safety
/// `out` holds `out_frames_max` frames of `channels` samples.
pub unsafe fn decode(
    guest: usize,
    rate: i32,
    channels: i32,
    packet: &[u8],
    out: *mut i16,
    out_frames_max: usize,
) -> Result<usize, OpusError> {
    let mut map = DECODERS.lock().unwrap();
    let map = map.get_or_insert_with(HashMap::new);
    if !map.contains_key(&guest) {
        map.insert(guest, Decoder::Single(OpusDecoder::new(rate as u32, channels as usize)?));
    }
    let out = std::slice::from_raw_parts_mut(out, out_frames_max * channels as usize);
    match map.get_mut(&guest) {
        Some(Decoder::Single(d)) => d.decode(packet, out, false),
        Some(Decoder::Multi(d)) => d.decode(packet, out, false),
        None => Err(OpusError::InternalError),
    }
}

pub fn reset(guest: usize) {
    match DECODERS.lock().unwrap().as_mut().and_then(|m| m.get_mut(&guest)) {
        Some(Decoder::Single(d)) => d.reset(),
        Some(Decoder::Multi(d)) => d.reset(),
        None => {}
    }
}

pub fn destroy(guest: usize) {
    if let Some(m) = DECODERS.lock().unwrap().as_mut() {
        m.remove(&guest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_decodes_resets_and_is_destroyed() {
        // A 20 ms stereo CELT frame of silence: code 0, no payload beyond the TOC byte's two filler bytes.
        let packet = [0xFC, 0xFF, 0xFE];
        let mut pcm = vec![1i16; 960 * 2];
        let n = unsafe { decode(0x1000, 48000, 2, &packet, pcm.as_mut_ptr(), 960) };
        assert_eq!(n.ok(), Some(960));
        assert!(pcm.iter().all(|&s| s.unsigned_abs() < 8), "not silence");
        reset(0x1000);
        destroy(0x1000);
        reset(0x1000);
        destroy(0x1000);
        // A rate the format does not have: no decoder.
        assert!(unsafe { decode(0x2000, 44100, 2, &packet, pcm.as_mut_ptr(), 960) }.is_err());
    }
}
