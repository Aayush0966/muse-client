// Dictation the way the website does it: a short-lived token from muse.ai,
// then microphone audio streamed to Meta's speech service, which sends the
// words back as it hears them. The microphone is open only while this runs.
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc::Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use wreq::ws::message::Message;

use super::auth;
use super::conn::request_id;
use super::error::{Error, Result};

const SERVICE: &str = "wss://shortwave.meta.ai/voyager/v1/asr/duplex";
/// What the service takes: 16 bit mono at this rate.
const RATE: u32 = 16_000;
/// 80 ms per PCM16 chunk (1280 samples * 2 bytes = 2560 bytes) for crisp streaming.
const CHUNK_BYTES: usize = (RATE as usize * 2 * 80) / 1000;
/// Maximum pre-connect audio kept while the speech session finishes opening (~2.4 s).
const MAX_PREBUF_CHUNKS: usize = 30;
/// Lead-in chunks kept ahead of the first detected speech while connecting (~240 ms).
const PREBUF_LEAD_CHUNKS: usize = 3;
/// PCM16 peak above which a pre-connect chunk counts as speech (~1% full scale).
const PREBUF_SPEECH_PEAK: i16 = 320;
/// One recording never runs longer than this.
const LONGEST: Duration = Duration::from_secs(300);

/// Number of real-time frequency bands reported to the voice UI.
pub const METER_BANDS: usize = 16;

/// Log-spaced center frequencies (Hz) across human speech formants for 16 kHz audio.
const BAND_FREQS: [f32; METER_BANDS] = [
    130.0, 175.0, 230.0, 300.0, 390.0, 500.0, 640.0, 810.0,
    1020.0, 1280.0, 1580.0, 1940.0, 2350.0, 2800.0, 3300.0, 3900.0,
];
const SPECTRUM_WINDOW: usize = 128;

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::failed("dictation", detail)
}

/// Shared warm HTTP/WebSocket client so TLS & HTTP/2 connections stay pooled
/// across dictation starts instead of rebuilding BoringSSL every click.
static CLIENT: LazyLock<Mutex<Option<wreq::Client>>> = LazyLock::new(Default::default);

fn shared_client() -> Result<wreq::Client> {
    if let Ok(guard) = CLIENT.lock() {
        if let Some(client) = guard.as_ref() {
            return Ok(client.clone());
        }
    }
    let client = auth::client()?;
    if let Ok(mut guard) = CLIENT.lock() {
        *guard = Some(client.clone());
    }
    Ok(client)
}

struct CachedToken {
    cookies_fp: u64,
    token: String,
    expires_at: Instant,
}

static TOKENS: LazyLock<Mutex<HashMap<String, CachedToken>>> = LazyLock::new(Default::default);

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Derive a conservative TTL from a JWT's `exp` claim when present, else 45 s.
fn token_ttl(token: &str) -> Duration {
    let parsed = (|| -> Option<Duration> {
        let payload = token.split('.').nth(1)?;
        let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(payload.trim_end_matches('='))
            .ok()?;
        let json: Value = serde_json::from_slice(&decoded).ok()?;
        let exp = json["exp"].as_u64()?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let left = exp.saturating_sub(now).saturating_sub(25);
        Some(Duration::from_secs(left.clamp(15, 240)))
    })();
    parsed.unwrap_or_else(|| Duration::from_secs(45))
}

fn cached_token(account: &str, cookies_fp: u64, min_left: Duration) -> Option<String> {
    let now = Instant::now();
    let guard = TOKENS.lock().ok()?;
    let entry = guard.get(account)?;
    (entry.cookies_fp == cookies_fp && entry.expires_at > now + min_left).then(|| entry.token.clone())
}

fn store_token(account: &str, cookies_fp: u64, token: &str) {
    let ttl = token_ttl(token);
    if let Ok(mut guard) = TOKENS.lock() {
        guard.insert(
            account.to_string(),
            CachedToken {
                cookies_fp,
                token: token.to_string(),
                expires_at: Instant::now() + ttl,
            },
        );
    }
}

fn invalidate_token(account: Option<&str>) {
    let Some(account) = account else { return };
    if let Ok(mut guard) = TOKENS.lock() {
        guard.remove(account);
    }
}

async fn fetch_fresh_token(client: &wreq::Client, cookies: &str) -> Result<String> {
    match auth::dictation_token(client, cookies).await {
        Ok(token) => Ok(token),
        Err(_) => {
            tokio::time::sleep(Duration::from_millis(300)).await;
            auth::dictation_token(client, cookies).await
        }
    }
}

/// Pre-warm the shared HTTP client and short-lived speech token for `account`
/// so clicking the mic starts streaming right away.
pub async fn warm_token(account: &str, cookies: &str) {
    let fp = hash_bytes(cookies.as_bytes());
    if cached_token(account, fp, Duration::from_secs(15)).is_some() {
        return;
    }
    let Ok(client) = shared_client() else { return };
    if let Ok(token) = auth::dictation_token(&client, cookies).await {
        store_token(account, fp, &token);
    }
}

/// What the microphone actually delivered, so a silent or dead device is
/// reported instead of looking like the speech service heard nothing.
#[derive(Default)]
pub struct MicStats {
    samples: AtomicU64,
    /// Loudest sample seen, times 1000.
    peak_milli: AtomicU32,
    error: Mutex<Option<String>>,
}

impl MicStats {
    fn saw(&self, peak: f32, count: usize) {
        self.samples.fetch_add(count as u64, Ordering::Relaxed);
        self.peak_milli.fetch_max((peak.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }

    fn failed(&self, error: String) {
        crate::debug::error(&format!("Muse dictation: microphone stream failed: {error}"));
        if let Ok(mut slot) = self.error.lock() {
            *slot = Some(error);
        }
    }

    /// Why nothing was heard, when the microphone is to blame.
    pub fn verdict(&self) -> Option<String> {
        if let Ok(slot) = self.error.lock() {
            if let Some(error) = slot.as_ref() {
                return Some(format!("the microphone stopped: {error}"));
            }
        }
        if self.samples.load(Ordering::Relaxed) == 0 {
            return Some("the microphone gave no sound at all — check the input device in system sound settings".into());
        }
        if self.peak_milli.load(Ordering::Relaxed) < 3 {
            return Some("the microphone was silent — check it is not muted and the right input device is selected".into());
        }
        None
    }

    pub fn summary(&self) -> String {
        format!(
            "samples={} peak={:.3}",
            self.samples.load(Ordering::Relaxed),
            self.peak_milli.load(Ordering::Relaxed) as f32 / 1000.0
        )
    }
}

/// Lock-free live microphone meter for the voice visualization UI.
/// Written in the real-time cpal callback with zero allocations and sampled
/// by the UI emitter task at ~30 fps.
pub struct MicMeter {
    level: AtomicU32,
    bands: [AtomicU32; METER_BANDS],
    live: AtomicBool,
}

impl Default for MicMeter {
    fn default() -> Self {
        Self {
            level: AtomicU32::new(0),
            bands: std::array::from_fn(|_| AtomicU32::new(0)),
            live: AtomicBool::new(false),
        }
    }
}

impl MicMeter {
    fn update(&self, level: f32, bands: &[f32; METER_BANDS]) {
        self.live.store(true, Ordering::Release);
        self.level.store((level.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
        for (slot, val) in self.bands.iter().zip(bands.iter()) {
            slot.store((val.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
        }
    }

    pub fn is_live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> (f32, [f32; METER_BANDS]) {
        let level = self.level.load(Ordering::Relaxed) as f32 / 1000.0;
        let bands = std::array::from_fn(|i| self.bands[i].load(Ordering::Relaxed) as f32 / 1000.0);
        (level, bands)
    }
}

/// Zero-allocation 16-band Goertzel voice-formant analyzer running at 16 kHz.
struct Spectrum {
    coeffs: [f32; METER_BANDS],
    window: [f32; SPECTRUM_WINDOW],
    pos: usize,
    level: f32,
    bands: [f32; METER_BANDS],
}

impl Spectrum {
    fn new() -> Self {
        let coeffs = std::array::from_fn(|i| {
            let omega = 2.0 * std::f32::consts::PI * BAND_FREQS[i] / RATE as f32;
            2.0 * omega.cos()
        });
        Self {
            coeffs,
            window: [0.0; SPECTRUM_WINDOW],
            pos: 0,
            level: 0.0,
            bands: [0.0; METER_BANDS],
        }
    }

    fn push_pcm16(&mut self, bytes: &[u8], meter: &MicMeter) {
        let mut updated = false;
        for pair in bytes.chunks_exact(2) {
            let sample = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0;
            self.window[self.pos] = sample;
            self.pos += 1;
            if self.pos >= SPECTRUM_WINDOW {
                self.analyze();
                self.pos = 0;
                updated = true;
            }
        }
        if updated {
            meter.update(self.level, &self.bands);
        }
    }

    fn analyze(&mut self) {
        let mut energy = 0.0f32;
        for &s in &self.window {
            energy += s * s;
        }
        let rms = (energy / SPECTRUM_WINDOW as f32).sqrt();
        // Perceptual curve: quiet voice lifts nicely, loud speech saturates smoothly.
        let target_level = ((rms * 5.2).sqrt()).clamp(0.0, 1.0);
        let alpha = if target_level > self.level { 0.55 } else { 0.22 };
        self.level += (target_level - self.level) * alpha;

        let n = SPECTRUM_WINDOW as f32;
        for (i, &coeff) in self.coeffs.iter().enumerate() {
            let (mut s1, mut s2) = (0.0f32, 0.0f32);
            for (idx, &x) in self.window.iter().enumerate() {
                // Lightweight triangle taper reduces spectral leakage across bands.
                let w = 1.0 - ((idx as f32 / (n * 0.5)) - 1.0).abs();
                let s0 = x * w + coeff * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
            let mag = (power.sqrt() / (n * 0.25)).clamp(0.0, 4.0);
            // Gentle perceptual lift with slight high-frequency compensation for consonants.
            let tilt = 1.0 + (i as f32 / METER_BANDS as f32) * 0.65;
            let target = ((mag * 2.4 * tilt).sqrt()).clamp(0.0, 1.0);
            let band_alpha = if target > self.bands[i] { 0.58 } else { 0.24 };
            self.bands[i] += (target - self.bands[i]) * band_alpha;
        }
    }
}

/// Finished sentences plus the one still being heard.
#[derive(Default)]
struct Words {
    done: String,
}

impl Words {
    /// The whole text so far, if this reply carries any.
    fn take(&mut self, reply: &Value) -> Option<String> {
        let heard = reply.get("transcript")?;
        let part = heard["transcript"].as_str().unwrap_or("").trim();
        let all = [self.done.as_str(), part].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        if heard["final"] == true {
            self.done = all.clone();
        }
        Some(all)
    }
}

fn chunk_peak_i16(bytes: &[u8]) -> i16 {
    let mut peak = 0i32;
    for pair in bytes.chunks_exact(2) {
        let v = i32::from(i16::from_le_bytes([pair[0], pair[1]])).abs();
        if v > peak {
            peak = v;
        }
    }
    peak.min(i32::from(i16::MAX)) as i16
}

/// Trim dead leading startup silence from buffered pre-connect chunks while
/// preserving a short lead-in ahead of any speech already spoken.
fn trim_preconnect(pre_buf: &mut VecDeque<Vec<u8>>) {
    match pre_buf.iter().position(|c| chunk_peak_i16(c) >= PREBUF_SPEECH_PEAK) {
        Some(first_speech) => {
            let drop_count = first_speech.saturating_sub(PREBUF_LEAD_CHUNKS);
            for _ in 0..drop_count {
                pre_buf.pop_front();
            }
        }
        // Only silence accumulated while connecting: drop stale dead air so
        // real-time streaming starts with zero backlog.
        None => pre_buf.clear(),
    }
}

/// Send `audio` to the speech service until its sender is dropped, calling
/// `heard` with the whole text each time it grows.
pub async fn transcribe(
    cookies: &str,
    audio: mpsc::UnboundedReceiver<Vec<u8>>,
    heard: impl FnMut(&str),
) -> Result<String> {
    transcribe_live(None, cookies, audio, || {}, heard).await
}

/// Like `transcribe`, with per-account token caching, automatic refresh on
/// expired cached tokens, smart pre-connect buffering, and an `on_ready`
/// callback fired the exact moment the speech service accepts the session.
pub async fn transcribe_live(
    account: Option<&str>,
    cookies: &str,
    mut audio: mpsc::UnboundedReceiver<Vec<u8>>,
    mut on_ready: impl FnMut(),
    mut heard: impl FnMut(&str),
) -> Result<String> {
    let client = shared_client()?;
    let cookies_fp = hash_bytes(cookies.as_bytes());

    let mut pre_buf: VecDeque<Vec<u8>> = VecDeque::with_capacity(MAX_PREBUF_CHUNKS);
    let mut mic_closed = false;

    // Drain any audio arriving while we fetch the token & open the WebSocket so
    // early speech isn't lost and bounded memory is kept.
    let mut allow_cache = true;
    let mut attempt = 0u8;
    let (mut socket, mut words, mut text) = loop {
        attempt += 1;
        let (token, from_cache) = match account.and_then(|a| allow_cache.then(|| cached_token(a, cookies_fp, Duration::from_secs(6))).flatten()) {
            Some(tok) => (tok, true),
            None => {
                let tok = fetch_fresh_token(&client, cookies).await?;
                if let Some(a) = account {
                    store_token(a, cookies_fp, &tok);
                }
                (tok, false)
            }
        };

        let id = request_id();
        let open = client.websocket(format!("{SERVICE}?sessionId={id}")).header("Origin", "https://muse.ai").send();
        let connect = tokio::time::timeout(Duration::from_secs(18), open).await;
        let response = match connect {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) if from_cache && attempt == 1 => {
                invalidate_token(account);
                allow_cache = false;
                continue;
            }
            Ok(Err(_)) => return Err(failed("could not reach the speech service")),
            Err(_) => return Err(failed("the speech service did not answer")),
        };
        let mut socket = match response.into_websocket().await {
            Ok(ws) => ws,
            Err(_) if from_cache && attempt == 1 => {
                invalidate_token(account);
                allow_cache = false;
                continue;
            }
            Err(_) => return Err(failed("the speech service refused the connection")),
        };
        let hello = json!({"mode": "DEFAULT", "authorization": {"accessToken": token}, "audioEncoding": "PCM_16KHZ", "model": "prod"});
        socket.send(Message::Text(hello.to_string().into())).await.map_err(failed)?;

        // Wait for session acceptance while buffering any early mic audio.
        let mut words = Words::default();
        let mut text = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
        let mut retry_fresh = false;
        let accepted = loop {
            tokio::select! {
                piece = audio.recv(), if !mic_closed => {
                    match piece {
                        Some(piece) => {
                            if pre_buf.len() >= MAX_PREBUF_CHUNKS {
                                pre_buf.pop_front();
                            }
                            pre_buf.push_back(piece);
                        }
                        None => mic_closed = true,
                    }
                }
                reply = tokio::time::timeout_at(deadline, socket.next()) => {
                    let reply = match reply {
                        Ok(Some(Ok(Message::Text(reply)))) => reply,
                        Ok(Some(Ok(Message::Close(_)))) | Ok(None) => {
                            if from_cache && attempt == 1 {
                                retry_fresh = true;
                                break false;
                            }
                            return Err(failed("the speech service closed the session before accepting"));
                        }
                        Ok(Some(Ok(_))) => continue,
                        Ok(Some(Err(e))) => {
                            if from_cache && attempt == 1 {
                                retry_fresh = true;
                                break false;
                            }
                            return Err(failed(e));
                        }
                        Err(_) => {
                            return Err(failed("the speech service did not accept the session — try again"));
                        }
                    };
                    let reply: Value = serde_json::from_str(reply.as_str()).map_err(failed)?;
                    if let Some(error) = reply.get("error").filter(|e| !e.is_null()) {
                        if from_cache && attempt == 1 {
                            retry_fresh = true;
                            break false;
                        }
                        return Err(failed(error["message"].as_str().unwrap_or("the speech service reported an error")));
                    }
                    if let Some(next) = words.take(&reply) {
                        if next != text {
                            text = next;
                            heard(&text);
                        }
                    }
                    if reply["sessionId"] == json!(id)
                        || reply.get("transcript").is_some()
                        || reply.get("audioProgress").is_some()
                    {
                        crate::debug::event("dictation", "speech service accepted the session");
                        break true;
                    }
                }
            }
        };

        if retry_fresh {
            let _ = SinkExt::close(&mut socket).await;
            invalidate_token(account);
            allow_cache = false;
            continue;
        }
        if accepted {
            break (socket, words, text);
        }
    };

    while let Ok(piece) = audio.try_recv() {
        if pre_buf.len() >= MAX_PREBUF_CHUNKS {
            pre_buf.pop_front();
        }
        pre_buf.push_back(piece);
    }
    on_ready();
    trim_preconnect(&mut pre_buf);

    let mut ended = false;
    let mut flush_pace = tokio::time::interval(Duration::from_millis(12));
    flush_pace.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        let patience = if ended { Duration::from_secs(5) } else { Duration::from_secs(30) };
        let flushing = !pre_buf.is_empty();
        tokio::select! {
            // Pace pre-connect speech backlog smoothly (~6.6x realtime) without
            // starving incoming replies or overwhelming the ASR ingress buffer.
            _ = flush_pace.tick(), if flushing && !ended => {
                if let Some(piece) = pre_buf.pop_front() {
                    socket.send(Message::Binary(piece.into())).await.map_err(failed)?;
                }
            }
            piece = audio.recv(), if !flushing && !ended && !mic_closed => {
                let message = match piece {
                    Some(piece) => Message::Binary(piece.into()),
                    None => {
                        mic_closed = true;
                        ended = true;
                        Message::Text(json!({"endStream": {}}).to_string().into())
                    }
                };
                socket.send(message).await.map_err(failed)?;
            }
            // If mic closed before we finished flushing pre_buf, send endStream once drained.
            _ = std::future::ready(()), if !flushing && mic_closed && !ended => {
                ended = true;
                socket.send(Message::Text(json!({"endStream": {}}).to_string().into())).await.map_err(failed)?;
            }
            reply = tokio::time::timeout(patience, socket.next()) => {
                let reply = match reply {
                    Ok(Some(Ok(Message::Text(reply)))) => reply,
                    Ok(Some(Ok(Message::Close(_)))) | Ok(None) => break,
                    Ok(Some(Ok(_))) => continue,
                    Ok(Some(Err(_))) | Err(_) if ended => break,
                    Ok(Some(Err(e))) => return Err(failed(e)),
                    Err(_) => return Err(failed("the speech service went quiet")),
                };
                let reply: Value = serde_json::from_str(reply.as_str()).map_err(failed)?;
                if let Some(error) = reply.get("error").filter(|e| !e.is_null()) {
                    return Err(failed(error["message"].as_str().unwrap_or("the speech service reported an error")));
                }
                if let Some(next) = words.take(&reply) {
                    if next != text {
                        text = next;
                        heard(&text);
                    }
                }
            }
        }
    }
    let _ = SinkExt::close(&mut socket).await;
    Ok(text)
}

/// Turns interleaved samples at the device's rate into 16 kHz mono bytes.
struct Resample {
    channels: usize,
    /// Input samples per output sample.
    step: f64,
    /// Input left over until the next output sample is due.
    due: f64,
    sum: f32,
    count: u32,
}

impl Resample {
    fn new(channels: u16, rate: u32) -> Resample {
        let step = rate as f64 / RATE as f64;
        Resample { channels: channels.max(1) as usize, step, due: step, sum: 0.0, count: 0 }
    }

    fn push(&mut self, input: &[f32]) -> Vec<u8> {
        let mut out = Vec::new();
        for frame in input.chunks_exact(self.channels) {
            self.sum += frame.iter().sum::<f32>() / self.channels as f32;
            self.count += 1;
            self.due -= 1.0;
            // A slower device than 16 kHz repeats samples.
            while self.due <= 0.0 {
                let value = if self.count > 0 { self.sum / self.count as f32 } else { frame[0] };
                out.extend_from_slice(&((value.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
                self.due += self.step;
                if self.due > 0.0 {
                    self.sum = 0.0;
                    self.count = 0;
                }
            }
        }
        out
    }
}

fn listen<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    out: mpsc::UnboundedSender<Vec<u8>>,
    stats: Arc<MicStats>,
    meter: Arc<MicMeter>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut resample = Resample::new(config.channels, config.sample_rate);
    let mut spectrum = Spectrum::new();
    let mut floats = Vec::new();
    // Quiet microphones (laptop mics behind noise cancellation) get a
    // fast, capped boost from the very first syllable so speech isn't missed.
    let mut gain = 1.0f32;
    let error_stats = stats.clone();
    let mut piece = Vec::with_capacity(CHUNK_BYTES * 2);
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                floats.clear();
                floats.extend(data.iter().map(|s| f32::from_sample_(*s)));
                let peak = floats.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                stats.saw(peak, floats.len());
                if peak > 0.003 {
                    let wanted = (0.48 / peak).clamp(1.0, 8.0);
                    let rate = if wanted > gain { 0.35 } else { 0.15 };
                    gain += (wanted - gain) * rate;
                }
                if gain > 1.01 {
                    for sample in floats.iter_mut() {
                        *sample = (*sample * gain).clamp(-1.0, 1.0);
                    }
                }
                let resampled = resample.push(&floats);
                spectrum.push_pcm16(&resampled, &meter);
                piece.extend_from_slice(&resampled);
                if piece.len() >= CHUNK_BYTES {
                    let _ = out.send(std::mem::take(&mut piece));
                }
            },
            move |error| error_stats.failed(error.to_string()),
            None,
        )
        .map_err(failed)
}

/// Record the default microphone until `stop` fires or is dropped. Runs on its
/// own thread: an audio stream may not move between threads. `ready` reports
/// whether the microphone opened.
pub fn record(
    out: mpsc::UnboundedSender<Vec<u8>>,
    stop: Receiver<()>,
    ready: tokio::sync::oneshot::Sender<Result<()>>,
    stats: Arc<MicStats>,
    meter: Arc<MicMeter>,
) {
    std::thread::spawn(move || {
        let open = || -> Result<cpal::Stream> {
            let device = cpal::default_host().default_input_device().ok_or_else(|| failed("no microphone was found"))?;
            let supported = device.default_input_config().map_err(failed)?;
            let config = supported.config();
            crate::debug::event(
                "dictation",
                &format!(
                    "microphone {:?} {:?} {}ch {}Hz",
                    device.description().map(|d| d.name().to_string()).unwrap_or_default(),
                    supported.sample_format(),
                    config.channels,
                    config.sample_rate
                ),
            );
            let stream = match supported.sample_format() {
                SampleFormat::F32 => listen::<f32>(&device, config, out, stats.clone(), meter.clone())?,
                SampleFormat::I16 => listen::<i16>(&device, config, out, stats.clone(), meter.clone())?,
                SampleFormat::I32 => listen::<i32>(&device, config, out, stats.clone(), meter.clone())?,
                SampleFormat::U16 => listen::<u16>(&device, config, out, stats.clone(), meter.clone())?,
                other => return Err(failed(format!("the microphone records {other}, which is not supported"))),
            };
            stream.play().map_err(failed)?;
            Ok(stream)
        };
        match open() {
            Ok(stream) => {
                let _ = ready.send(Ok(()));
                // Wait to be stopped, or for the longest a recording may run.
                let _ = stop.recv_timeout(LONGEST);
                drop(stream);
            }
            Err(error) => {
                let _ = ready.send(Err(error));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_becomes_16k_mono() {
        // One second of 48 kHz stereo.
        let out = Resample::new(2, 48_000).push(&vec![0.5f32; 96_000]);
        assert_eq!(out.len(), 32_000);
        assert_eq!(i16::from_le_bytes([out[0], out[1]]), 16383);
        // An odd rate stays on time across pieces.
        let mut odd = Resample::new(1, 44_100);
        let total: usize = (0..100).map(|_| odd.push(&vec![0.0f32; 441]).len()).sum();
        assert!((31_998..=32_002).contains(&total), "{total}");
        // Slower than 16 kHz repeats samples.
        assert_eq!(Resample::new(1, 8_000).push(&vec![0.0f32; 8_000]).len(), 32_000);
    }

    #[test]
    fn sentences_add_up() {
        let mut words = Words::default();
        let say = |text: &str, done: bool| json!({"transcript": {"transcript": text, "final": done}});
        assert_eq!(words.take(&say("Water the", false)).unwrap(), "Water the");
        assert_eq!(words.take(&say("Water the plants.", true)).unwrap(), "Water the plants.");
        assert_eq!(words.take(&say("Then", false)).unwrap(), "Water the plants. Then");
        assert!(words.take(&json!({"audioProgress": {}})).is_none());
    }

    #[test]
    fn preconnect_trim_drops_dead_silence_and_keeps_speech_with_lead_in() {
        let silent = || 0i16.to_le_bytes().repeat(160);
        let loud = || 4000i16.to_le_bytes().repeat(160);

        // Pure silence while connecting is cleared completely.
        let mut all_quiet: VecDeque<Vec<u8>> = (0..10).map(|_| silent()).collect();
        trim_preconnect(&mut all_quiet);
        assert!(all_quiet.is_empty());

        // Speech starting at index 8 keeps PREBUF_LEAD_CHUNKS silent lead-in + speech.
        let mut with_speech: VecDeque<Vec<u8>> = (0..8).map(|_| silent()).collect();
        with_speech.push_back(loud());
        with_speech.push_back(loud());
        trim_preconnect(&mut with_speech);
        assert_eq!(with_speech.len(), PREBUF_LEAD_CHUNKS + 2);
        assert_eq!(chunk_peak_i16(&with_speech[0]), 0);
        assert_eq!(chunk_peak_i16(&with_speech[PREBUF_LEAD_CHUNKS]), 4000);
    }

    #[test]
    fn spectrum_meter_responds_to_voice_tone() {
        let meter = MicMeter::default();
        let mut spec = Spectrum::new();
        assert!(!meter.is_live());
        // 500 Hz sine wave for 256 samples at 16 kHz.
        let mut pcm = Vec::with_capacity(512);
        for i in 0..256 {
            let s = (2.0 * std::f32::consts::PI * 500.0 * i as f32 / RATE as f32).sin() * 0.5;
            pcm.extend_from_slice(&((s * 32767.0) as i16).to_le_bytes());
        }
        spec.push_pcm16(&pcm, &meter);
        assert!(meter.is_live());
        let (level, bands) = meter.snapshot();
        assert!(level > 0.3, "expected audible level, got {level}");
        // Band 5 is 500 Hz; should be stronger than the distant 3900 Hz band.
        assert!(bands[5] > bands[15], "500Hz band ({}) should beat 3900Hz ({})", bands[5], bands[15]);
    }
}
