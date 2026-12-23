// Full-duplex 48 kHz mono audio I/O for official Muse voice calls:
// cpal microphone + speaker, zero-drift 48 kHz fast path + clean linear
// resampling for other rates, WebRTC AEC3 + NS + AGC2 on a dedicated worker
// thread, and an adaptive Cosmos DTX playout buffer with click-free fades.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::time::Instant;

use aec3::nodes::audio::AudioFormat;
use aec3::pipelines::linear::{self, LinearPipeline};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use tokio::sync::mpsc;

use super::super::error::{Error, Result};
use super::opus::{CALL_RATE, FRAME_SAMPLES};

/// 10 ms block at 48 kHz mono (what AEC3 operates on).
const BLOCK_SAMPLES: usize = 480;
/// Cap buffered playback at 900 ms so lag never snowballs.
const MAX_PLAYOUT_SAMPLES: usize = CALL_RATE as usize * 9 / 10;
/// Base prefill (120 ms) absorbs Cosmos's 40 ms TCP bursts + network jitter.
const BASE_PREFILL_SAMPLES: usize = CALL_RATE as usize * 12 / 100;
/// Adaptive ceiling (400 ms) when network jitter causes mid-sentence underruns.
const MAX_PREFILL_SAMPLES: usize = CALL_RATE as usize * 40 / 100;
/// 4 ms fade ramp (192 samples at 48 kHz) eliminates clicks/pops on pauses.
const FADE_SAMPLES: usize = 192;

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::failed("voice.audio", detail)
}

fn build_aec() -> Result<LinearPipeline> {
    let format = AudioFormat::ten_ms(CALL_RATE, 1);
    linear::builder(format, format)
        .initial_delay_ms(60)
        .build()
        .map_err(|e| failed(format!("AEC3 init failed: {e}")))
}

/// Resamples interleaved multi-channel `f32` audio into 48 kHz mono `f32`.
struct InputResampler {
    channels: usize,
    native_48k: bool,
    step: f64,
    due: f64,
    sum: f32,
    count: u32,
}

impl InputResampler {
    fn new(channels: u16, rate: u32) -> Self {
        let step = rate as f64 / CALL_RATE as f64;
        Self {
            channels: channels.max(1) as usize,
            native_48k: rate == CALL_RATE,
            step,
            due: step,
            sum: 0.0,
            count: 0,
        }
    }

    fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.native_48k {
            if self.channels == 1 {
                out.extend(input.iter().map(|s| s.clamp(-1.0, 1.0)));
            } else {
                let inv = 1.0 / self.channels as f32;
                for frame in input.chunks_exact(self.channels) {
                    let mono = frame.iter().sum::<f32>() * inv;
                    out.push(mono.clamp(-1.0, 1.0));
                }
            }
            return;
        }
        let inv = 1.0 / self.channels as f32;
        for frame in input.chunks_exact(self.channels) {
            self.sum += frame.iter().sum::<f32>() * inv;
            self.count += 1;
            self.due -= 1.0;
            while self.due <= 0.0 {
                let value = if self.count > 0 { self.sum / self.count as f32 } else { frame[0] };
                out.push(value.clamp(-1.0, 1.0));
                self.due += self.step;
                if self.due > 0.0 {
                    self.sum = 0.0;
                    self.count = 0;
                }
            }
        }
    }
}

/// Resamples 48 kHz mono `f32` into the speaker's native sample rate, with a
/// zero-drift direct passthrough when the speaker already runs at 48 kHz.
struct OutputResampler {
    native_48k: bool,
    step: f64,
    pos: f64,
    prev: f32,
    curr: f32,
    primed: bool,
}

impl OutputResampler {
    fn new(device_rate: u32) -> Self {
        Self {
            native_48k: device_rate == CALL_RATE,
            step: CALL_RATE as f64 / device_rate.max(8_000) as f64,
            pos: 0.0,
            prev: 0.0,
            curr: 0.0,
            primed: false,
        }
    }

    #[inline]
    fn next_sample(&mut self, mut pull_48k: impl FnMut() -> f32) -> f32 {
        if self.native_48k {
            return pull_48k().clamp(-1.0, 1.0);
        }
        if !self.primed {
            self.prev = pull_48k();
            self.curr = pull_48k();
            self.primed = true;
        }
        while self.pos >= 1.0 {
            self.prev = self.curr;
            self.curr = pull_48k();
            self.pos -= 1.0;
        }
        let t = self.pos as f32;
        let out = self.prev + (self.curr - self.prev) * t;
        self.pos += self.step;
        out.clamp(-1.0, 1.0)
    }
}

/// Adaptive, click-free playout queue for Cosmos Opus DTX audio (48 kHz mono).
/// Starts after `target_prefill` samples (120 ms default), ramps up gently if
/// packets arrive late mid-sentence, eases back after clean pauses, and applies
/// a 4 ms fade-in/out on silence transitions so there are never clicks or pops.
struct Playout {
    buf: VecDeque<f32>,
    playing: bool,
    target_prefill: usize,
    first_queued: Option<Instant>,
    last_push: Option<Instant>,
    fade_in: usize,
    last_sample: f32,
    fade_out_left: usize,
}

impl Playout {
    fn new() -> Self {
        Self {
            buf: VecDeque::with_capacity(MAX_PLAYOUT_SAMPLES),
            playing: false,
            target_prefill: BASE_PREFILL_SAMPLES,
            first_queued: None,
            last_push: None,
            fade_in: 0,
            last_sample: 0.0,
            fade_out_left: 0,
        }
    }

    fn push_pcm_i16(&mut self, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        let now = Instant::now();
        // Clean pause between sentences: ease prefill target back toward base.
        if self.last_push.is_some_and(|t| now.duration_since(t).as_millis() >= 600) {
            self.target_prefill = (self.target_prefill.saturating_sub(CALL_RATE as usize / 25))
                .max(BASE_PREFILL_SAMPLES);
        }
        if self.buf.is_empty() {
            self.first_queued = Some(now);
        }
        self.last_push = Some(now);
        for &s in samples {
            if self.buf.len() >= MAX_PLAYOUT_SAMPLES {
                self.buf.pop_front();
            }
            self.buf.push_back(s as f32 / 32768.0);
        }
    }

    /// Called when Cosmos sends a 1-byte DTX end-of-speech marker: flush any
    /// queued tail immediately instead of waiting for prefill.
    fn flush_dtx(&mut self) {
        if !self.buf.is_empty() && !self.playing {
            self.playing = true;
            self.fade_in = 0;
        }
    }

    fn pop_sample(&mut self) -> f32 {
        if !self.playing {
            // Smoothly decay out if we just stopped playing.
            if self.fade_out_left > 0 {
                self.fade_out_left -= 1;
                let gain = self.fade_out_left as f32 / FADE_SAMPLES as f32;
                return self.last_sample * gain;
            }
            let ready = self.buf.len() >= self.target_prefill
                || self.first_queued.is_some_and(|at| at.elapsed().as_millis() >= 200 && !self.buf.is_empty());
            if !ready {
                return 0.0;
            }
            self.playing = true;
            self.fade_in = 0;
        }
        match self.buf.pop_front() {
            Some(mut s) => {
                if self.fade_in < FADE_SAMPLES {
                    s *= self.fade_in as f32 / FADE_SAMPLES as f32;
                    self.fade_in += 1;
                }
                self.last_sample = s;
                s
            }
            None => {
                // Mid-sentence underrun (we pushed audio recently): raise prefill
                // so the next burst doesn't stutter.
                if self.last_push.is_some_and(|t| t.elapsed().as_millis() < 180) {
                    self.target_prefill = (self.target_prefill + CALL_RATE as usize / 16)
                        .min(MAX_PREFILL_SAMPLES);
                }
                self.playing = false;
                self.first_queued = None;
                self.fade_out_left = FADE_SAMPLES;
                self.last_sample
            }
        }
    }
}

enum AecMsg {
    Render(Vec<f32>),
    Capture(Vec<f32>),
}

/// Send + Sync audio state shared between the RTC task and cpal callbacks.
struct SharedAudio {
    playout: Mutex<Playout>,
    /// Last speaker peak (x1000) so the UI can show when Muse is talking.
    muse_level: AtomicU32,
}

impl SharedAudio {
    fn new() -> Self {
        Self {
            playout: Mutex::new(Playout::new()),
            muse_level: AtomicU32::new(0),
        }
    }
}

/// Handle to the running full-duplex audio + AEC3 threads. Drop to close.
pub struct DuplexAudio {
    shared: Arc<SharedAudio>,
    stop: Option<std_mpsc::Sender<()>>,
}

impl DuplexAudio {
    /// Open the default mic & speaker and start the dedicated AEC3 worker.
    /// Outgoing 20 ms 48 kHz mono `i16` frames are sent on `mic_tx`.
    pub fn open(mic_tx: mpsc::UnboundedSender<Vec<i16>>, muted: Arc<AtomicBool>) -> Result<Self> {
        let shared = Arc::new(SharedAudio::new());
        let shared_thread = shared.clone();
        let (stop_tx, stop_rx) = std_mpsc::channel();
        let (ready_tx, ready_rx) = std_mpsc::channel::<Result<()>>();
        let (aec_tx, aec_rx) = std_mpsc::sync_channel::<AecMsg>(256);

        // Single-threaded AEC3 worker owns LinearPipeline (no Mutex in RT callbacks).
        let (aec_ready_tx, aec_ready_rx) = std_mpsc::channel::<Result<()>>();
        std::thread::Builder::new()
            .name("muse-voice-aec".into())
            .spawn(move || {
                let mut pipeline = match build_aec() {
                    Ok(p) => {
                        let _ = aec_ready_tx.send(Ok(()));
                        p
                    }
                    Err(e) => {
                        let _ = aec_ready_tx.send(Err(e));
                        return;
                    }
                };
                let mut clean_10ms = vec![0.0f32; BLOCK_SAMPLES];
                let mut out_20ms = Vec::with_capacity(FRAME_SAMPLES);
                while let Ok(msg) = aec_rx.recv() {
                    match msg {
                        AecMsg::Render(frame) => {
                            if frame.len() == BLOCK_SAMPLES {
                                let _ = pipeline.handle_render_frame(&frame);
                            }
                        }
                        AecMsg::Capture(frame) => {
                            if frame.len() != BLOCK_SAMPLES {
                                continue;
                            }
                            let processed = match pipeline.process_capture_frame(&frame, &mut clean_10ms) {
                                Ok(true) => &clean_10ms[..],
                                _ => &frame[..],
                            };
                            if muted.load(Ordering::Relaxed) {
                                out_20ms.extend(std::iter::repeat_n(0i16, BLOCK_SAMPLES));
                            } else {
                                out_20ms.extend(processed.iter().map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16));
                            }
                            if out_20ms.len() >= FRAME_SAMPLES {
                                let pcm: Vec<i16> = out_20ms.drain(..FRAME_SAMPLES).collect();
                                if mic_tx.send(pcm).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                }
            })
            .map_err(|e| failed(format!("AEC thread failed: {e}")))?;

        aec_ready_rx
            .recv()
            .map_err(|_| failed("AEC thread exited unexpectedly"))??;

        std::thread::Builder::new()
            .name("muse-voice-audio".into())
            .spawn(move || {
                match open_streams(shared_thread, aec_tx) {
                    Ok((_in_stream, _out_stream)) => {
                        let _ = ready_tx.send(Ok(()));
                        let _ = stop_rx.recv();
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| failed(format!("audio thread failed: {e}")))?;

        ready_rx
            .recv()
            .map_err(|_| failed("audio thread exited unexpectedly"))??;

        Ok(Self { shared, stop: Some(stop_tx) })
    }

    /// Enqueue decoded 48 kHz mono PCM from Muse for speaker playback.
    pub fn play(&self, pcm: &[i16]) {
        if let Ok(mut playout) = self.shared.playout.lock() {
            playout.push_pcm_i16(pcm);
        }
    }

    /// Flush any queued tail on a Cosmos 1-byte DTX stop packet.
    pub fn flush_dtx(&self) {
        if let Ok(mut playout) = self.shared.playout.lock() {
            playout.flush_dtx();
        }
    }

    /// Whether Muse's speaker output currently has audible speech.
    pub fn muse_speaking(&self) -> bool {
        self.shared.muse_level.load(Ordering::Relaxed) >= 12
    }
}

impl Drop for DuplexAudio {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
    }
}

fn build_input<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    aec_tx: std_mpsc::SyncSender<AecMsg>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut resampler = InputResampler::new(config.channels, config.sample_rate);
    let mut floats = Vec::new();
    let mut pending_48k = Vec::with_capacity(BLOCK_SAMPLES * 4);

    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                floats.clear();
                floats.extend(data.iter().map(|s| f32::from_sample_(*s)));
                resampler.push(&floats, &mut pending_48k);
                while pending_48k.len() >= BLOCK_SAMPLES {
                    let block: Vec<f32> = pending_48k.drain(..BLOCK_SAMPLES).collect();
                    let _ = aec_tx.try_send(AecMsg::Capture(block));
                }
            },
            |e| crate::debug::error(&format!("voice mic error: {e}")),
            None,
        )
        .map_err(failed)
}

fn build_output<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: Arc<SharedAudio>,
    aec_tx: std_mpsc::SyncSender<AecMsg>,
) -> Result<cpal::Stream>
where
    T: SizedSample + cpal::FromSample<f32>,
{
    let channels = config.channels.max(1) as usize;
    let mut resampler = OutputResampler::new(config.sample_rate);
    let mut render_10ms = Vec::with_capacity(BLOCK_SAMPLES);

    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let mut playout = match shared.playout.lock() {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
                for frame in data.chunks_mut(channels) {
                    let sample = resampler.next_sample(|| {
                        let s = playout.pop_sample();
                        render_10ms.push(s);
                        if render_10ms.len() >= BLOCK_SAMPLES {
                            let peak = render_10ms.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                            shared.muse_level.store((peak * 1000.0) as u32, Ordering::Relaxed);
                            let block = std::mem::replace(&mut render_10ms, Vec::with_capacity(BLOCK_SAMPLES));
                            let _ = aec_tx.try_send(AecMsg::Render(block));
                        }
                        s
                    });
                    let out = T::from_sample_(sample);
                    for slot in frame.iter_mut() {
                        *slot = out;
                    }
                }
            },
            |e| crate::debug::error(&format!("voice speaker error: {e}")),
            None,
        )
        .map_err(failed)
}

fn open_streams(
    shared: Arc<SharedAudio>,
    aec_tx: std_mpsc::SyncSender<AecMsg>,
) -> Result<(cpal::Stream, cpal::Stream)> {
    let host = cpal::default_host();
    let in_dev = host.default_input_device().ok_or_else(|| failed("no microphone was found"))?;
    let out_dev = host.default_output_device().ok_or_else(|| failed("no speaker was found"))?;
    let in_sup = in_dev.default_input_config().map_err(failed)?;
    let out_sup = out_dev.default_output_config().map_err(failed)?;

    let in_stream = match in_sup.sample_format() {
        SampleFormat::F32 => build_input::<f32>(&in_dev, in_sup.config(), aec_tx.clone())?,
        SampleFormat::I16 => build_input::<i16>(&in_dev, in_sup.config(), aec_tx.clone())?,
        SampleFormat::I32 => build_input::<i32>(&in_dev, in_sup.config(), aec_tx.clone())?,
        SampleFormat::U16 => build_input::<u16>(&in_dev, in_sup.config(), aec_tx.clone())?,
        other => return Err(failed(format!("unsupported microphone format {other}"))),
    };
    let out_stream = match out_sup.sample_format() {
        SampleFormat::F32 => build_output::<f32>(&out_dev, out_sup.config(), shared, aec_tx)?,
        SampleFormat::I16 => build_output::<i16>(&out_dev, out_sup.config(), shared, aec_tx)?,
        SampleFormat::I32 => build_output::<i32>(&out_dev, out_sup.config(), shared, aec_tx)?,
        SampleFormat::U16 => build_output::<u16>(&out_dev, out_sup.config(), shared, aec_tx)?,
        other => return Err(failed(format!("unsupported speaker format {other}"))),
    };

    out_stream.play().map_err(failed)?;
    in_stream.play().map_err(failed)?;
    Ok((in_stream, out_stream))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playout_prefills_fades_and_drains_cleanly_on_dtx_pause() {
        let mut p = Playout::new();
        assert_eq!(p.pop_sample(), 0.0);
        // Push 140 ms of signal (> 120 ms base prefill).
        p.push_pcm_i16(&vec![16384i16; 6720]);
        // First sample fades in from 0 (no pop).
        assert_eq!(p.pop_sample(), 0.0);
        for _ in 1..FADE_SAMPLES {
            let _ = p.pop_sample();
        }
        // Full volume after ramp.
        assert!(p.pop_sample() > 0.45);
        for _ in (FADE_SAMPLES + 1)..6720 {
            assert!(p.pop_sample() > 0.45);
        }
        // Underrun fades smoothly down to 0 without a hard step.
        let _ = p.pop_sample();
        for _ in 0..FADE_SAMPLES {
            let _ = p.pop_sample();
        }
        assert_eq!(p.pop_sample(), 0.0);
    }

    #[test]
    fn aec3_pipeline_processes_10ms_48k_frames() {
        let mut aec = build_aec().unwrap();
        let render = vec![0.05f32; BLOCK_SAMPLES];
        let capture = vec![0.05f32; BLOCK_SAMPLES];
        let mut out = vec![0.0f32; BLOCK_SAMPLES];
        aec.handle_render_frame(&render).unwrap();
        let produced = aec.process_capture_frame(&capture, &mut out).unwrap();
        assert!(produced);
    }
}
