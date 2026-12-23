// Thin, safe FFI wrapper over system `libopus` (48 kHz mono VOIP, 20 ms frames).
// Linked dynamically via pkg-config in build.rs when available (`cfg(has_opus)`).
use super::super::error::{Error, Result};

pub const CALL_RATE: u32 = 48_000;
/// 20 ms at 48 kHz mono.
pub const FRAME_SAMPLES: usize = 960;

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::failed("opus", detail)
}

#[cfg(has_opus)]
mod sys {
    use std::ffi::c_int;

    pub const OPUS_OK: c_int = 0;
    pub const OPUS_APPLICATION_VOIP: c_int = 2048;
    pub const OPUS_SET_BITRATE_REQUEST: c_int = 4002;
    pub const OPUS_SET_INBAND_FEC_REQUEST: c_int = 4012;
    pub const OPUS_SET_SIGNAL_REQUEST: c_int = 4024;
    pub const OPUS_SIGNAL_VOICE: c_int = 3001;

    #[repr(C)]
    pub struct OpusEncoder {
        _private: [u8; 0],
    }

    #[repr(C)]
    pub struct OpusDecoder {
        _private: [u8; 0],
    }

    unsafe extern "C" {
        pub fn opus_encoder_create(fs: i32, channels: c_int, application: c_int, error: *mut c_int) -> *mut OpusEncoder;
        pub fn opus_encoder_destroy(st: *mut OpusEncoder);
        pub fn opus_encode(
            st: *mut OpusEncoder,
            pcm: *const i16,
            frame_size: c_int,
            data: *mut u8,
            max_data_bytes: i32,
        ) -> i32;
        pub fn opus_encoder_ctl(st: *mut OpusEncoder, request: c_int, ...) -> c_int;

        pub fn opus_decoder_create(fs: i32, channels: c_int, error: *mut c_int) -> *mut OpusDecoder;
        pub fn opus_decoder_destroy(st: *mut OpusDecoder);
        pub fn opus_decode(
            st: *mut OpusDecoder,
            data: *const u8,
            len: i32,
            pcm: *mut i16,
            frame_size: c_int,
            decode_fec: c_int,
        ) -> c_int;
    }
}

pub struct Encoder {
    #[cfg(has_opus)]
    raw: *mut sys::OpusEncoder,
}

unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new() -> Result<Self> {
        #[cfg(has_opus)]
        {
            let mut err = 0;
            let raw = unsafe { sys::opus_encoder_create(CALL_RATE as i32, 1, sys::OPUS_APPLICATION_VOIP, &mut err) };
            if raw.is_null() || err != sys::OPUS_OK {
                return Err(failed(format!("could not create Opus encoder (code {err})")));
            }
            unsafe {
                let _ = sys::opus_encoder_ctl(raw, sys::OPUS_SET_BITRATE_REQUEST, 32_000i32);
                let _ = sys::opus_encoder_ctl(raw, sys::OPUS_SET_INBAND_FEC_REQUEST, 1i32);
                let _ = sys::opus_encoder_ctl(raw, sys::OPUS_SET_SIGNAL_REQUEST, sys::OPUS_SIGNAL_VOICE);
            }
            Ok(Self { raw })
        }
        #[cfg(not(has_opus))]
        {
            Err(failed("libopus was not found at build time — install libopus-dev / opus and rebuild"))
        }
    }

    /// Encode one 20 ms (960 sample) 48 kHz mono PCM frame.
    pub fn encode(&mut self, pcm: &[i16]) -> Result<Vec<u8>> {
        if pcm.len() != FRAME_SAMPLES {
            return Err(failed(format!("expected {FRAME_SAMPLES} samples, got {}", pcm.len())));
        }
        #[cfg(has_opus)]
        {
            let mut out = vec![0u8; 4000];
            let n = unsafe { sys::opus_encode(self.raw, pcm.as_ptr(), FRAME_SAMPLES as i32, out.as_mut_ptr(), out.len() as i32) };
            if n < 0 {
                return Err(failed(format!("Opus encode failed (code {n})")));
            }
            out.truncate(n as usize);
            Ok(out)
        }
        #[cfg(not(has_opus))]
        {
            let _ = pcm;
            Err(failed("libopus unavailable"))
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        #[cfg(has_opus)]
        unsafe {
            sys::opus_encoder_destroy(self.raw);
        }
    }
}

pub struct Decoder {
    #[cfg(has_opus)]
    raw: *mut sys::OpusDecoder,
}

unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Result<Self> {
        #[cfg(has_opus)]
        {
            let mut err = 0;
            let raw = unsafe { sys::opus_decoder_create(CALL_RATE as i32, 1, &mut err) };
            if raw.is_null() || err != sys::OPUS_OK {
                return Err(failed(format!("could not create Opus decoder (code {err})")));
            }
            Ok(Self { raw })
        }
        #[cfg(not(has_opus))]
        {
            Err(failed("libopus was not found at build time — install libopus-dev / opus and rebuild"))
        }
    }

    /// Decode one Opus packet into 48 kHz mono PCM.
    /// Returns an empty vec for 1-byte Cosmos DTX silence markers.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<i16>> {
        if packet.len() <= 1 {
            return Ok(Vec::new());
        }
        #[cfg(has_opus)]
        {
            // Up to 120 ms per Opus packet (5760 samples at 48 kHz).
            let mut pcm = vec![0i16; 5760];
            let n = unsafe {
                sys::opus_decode(self.raw, packet.as_ptr(), packet.len() as i32, pcm.as_mut_ptr(), pcm.len() as i32, 0)
            };
            if n < 0 {
                return Err(failed(format!("Opus decode failed (code {n})")));
            }
            pcm.truncate(n as usize);
            Ok(pcm)
        }
        #[cfg(not(has_opus))]
        {
            let _ = packet;
            Err(failed("libopus unavailable"))
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        #[cfg(has_opus)]
        unsafe {
            sys::opus_decoder_destroy(self.raw);
        }
    }
}

pub fn available() -> bool {
    cfg!(has_opus)
}

#[cfg(all(test, has_opus))]
mod tests {
    use super::*;

    #[test]
    fn opus_round_trips_a_20ms_tone() {
        let mut enc = Encoder::new().unwrap();
        let mut dec = Decoder::new().unwrap();
        let pcm: Vec<i16> = (0..FRAME_SAMPLES)
            .map(|i| ((2.0 * std::f32::consts::PI * 440.0 * i as f32 / CALL_RATE as f32).sin() * 12000.0) as i16)
            .collect();
        let packet = enc.encode(&pcm).unwrap();
        assert!(packet.len() > 2);
        let decoded = dec.decode(&packet).unwrap();
        assert_eq!(decoded.len(), FRAME_SAMPLES);
        let peak = decoded.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        assert!(peak > 1000, "decoded signal too quiet: {peak}");
        // Cosmos 1-byte DTX stop packet returns empty without error.
        assert!(dec.decode(&[0xf8]).unwrap().is_empty());
    }
}
