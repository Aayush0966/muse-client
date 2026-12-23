// Thin, safe FFI wrapper over bundled static `libopus` (48 kHz mono VOIP,
// 20 ms frames), via opusic-sys. No system libopus needed to build or run.
use super::super::error::{Error, Result};

pub const CALL_RATE: u32 = 48_000;
/// 20 ms at 48 kHz mono.
pub const FRAME_SAMPLES: usize = 960;

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::failed("opus", detail)
}

mod sys {
    pub use opusic_sys::{
        OPUS_APPLICATION_VOIP, OPUS_OK, OPUS_SET_BITRATE_REQUEST, OPUS_SET_COMPLEXITY_REQUEST,
        OPUS_SET_INBAND_FEC_REQUEST, OPUS_SET_PACKET_LOSS_PERC_REQUEST, OPUS_SET_SIGNAL_REQUEST,
        OPUS_SIGNAL_VOICE, OpusDecoder, OpusEncoder, opus_decode, opus_decoder_create,
        opus_decoder_destroy, opus_encode, opus_encoder_create, opus_encoder_ctl,
        opus_encoder_destroy,
    };
}

pub struct Encoder {
    raw: *mut sys::OpusEncoder,
}

unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new() -> Result<Self> {
        let mut err = 0;
        let raw = unsafe {
            sys::opus_encoder_create(CALL_RATE as i32, 1, sys::OPUS_APPLICATION_VOIP, &mut err)
        };
        if raw.is_null() || err != sys::OPUS_OK {
            return Err(failed(format!(
                "could not create Opus encoder (code {err})"
            )));
        }
        unsafe {
            let _ = sys::opus_encoder_ctl(raw, sys::OPUS_SET_BITRATE_REQUEST, 32_000i32);
            let _ = sys::opus_encoder_ctl(raw, sys::OPUS_SET_COMPLEXITY_REQUEST, 6i32);
            let _ = sys::opus_encoder_ctl(raw, sys::OPUS_SET_INBAND_FEC_REQUEST, 1i32);
            let _ = sys::opus_encoder_ctl(raw, sys::OPUS_SET_PACKET_LOSS_PERC_REQUEST, 5i32);
            let _ =
                sys::opus_encoder_ctl(raw, sys::OPUS_SET_SIGNAL_REQUEST, sys::OPUS_SIGNAL_VOICE);
        }
        Ok(Self { raw })
    }

    /// Encode one 20 ms (960 sample) 48 kHz mono PCM frame.
    pub fn encode(&mut self, pcm: &[i16]) -> Result<Vec<u8>> {
        if pcm.len() != FRAME_SAMPLES {
            return Err(failed(format!(
                "expected {FRAME_SAMPLES} samples, got {}",
                pcm.len()
            )));
        }
        let mut out = vec![0u8; 4000];
        let n = unsafe {
            sys::opus_encode(
                self.raw,
                pcm.as_ptr(),
                FRAME_SAMPLES as i32,
                out.as_mut_ptr(),
                out.len() as i32,
            )
        };
        if n < 0 {
            return Err(failed(format!("Opus encode failed (code {n})")));
        }
        out.truncate(n as usize);
        Ok(out)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            sys::opus_encoder_destroy(self.raw);
        }
    }
}

pub struct Decoder {
    raw: *mut sys::OpusDecoder,
}

unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Result<Self> {
        let mut err = 0;
        let raw = unsafe { sys::opus_decoder_create(CALL_RATE as i32, 1, &mut err) };
        if raw.is_null() || err != sys::OPUS_OK {
            return Err(failed(format!(
                "could not create Opus decoder (code {err})"
            )));
        }
        Ok(Self { raw })
    }

    /// Decode one Opus packet into 48 kHz mono PCM.
    /// Returns an empty vec for 1-byte Cosmos DTX silence markers.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<i16>> {
        if packet.len() <= 1 {
            return Ok(Vec::new());
        }
        // Up to 120 ms per Opus packet (5760 samples at 48 kHz).
        let mut pcm = vec![0i16; 5760];
        let n = unsafe {
            sys::opus_decode(
                self.raw,
                packet.as_ptr(),
                packet.len() as i32,
                pcm.as_mut_ptr(),
                pcm.len() as i32,
                0,
            )
        };
        if n < 0 {
            return Err(failed(format!("Opus decode failed (code {n})")));
        }
        pcm.truncate(n as usize);
        Ok(pcm)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            sys::opus_decoder_destroy(self.raw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opus_round_trips_a_20ms_tone() {
        let mut enc = Encoder::new().unwrap();
        let mut dec = Decoder::new().unwrap();
        let pcm: Vec<i16> = (0..FRAME_SAMPLES)
            .map(|i| {
                ((2.0 * std::f32::consts::PI * 440.0 * i as f32 / CALL_RATE as f32).sin() * 12000.0)
                    as i16
            })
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
