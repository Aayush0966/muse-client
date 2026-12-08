// Dictation the way the website does it: a short-lived token from muse.ai,
// then microphone audio streamed to Meta's speech service, which sends the
// words back as it hears them. The microphone is open only while this runs.
use std::sync::mpsc::Receiver;
use std::time::Duration;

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
/// One recording never runs longer than this.
const LONGEST: Duration = Duration::from_secs(300);

fn failed(detail: impl std::fmt::Display) -> Error {
    Error::failed("dictation", detail)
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

/// Send `audio` to the speech service until its sender is dropped, calling
/// `heard` with the whole text each time it grows.
pub async fn transcribe(
    cookies: &str,
    mut audio: mpsc::UnboundedReceiver<Vec<u8>>,
    mut heard: impl FnMut(&str),
) -> Result<String> {
    let client = auth::client()?;
    let token = auth::dictation_token(&client, cookies).await?;
    let id = request_id();
    let open = client.websocket(format!("{SERVICE}?sessionId={id}")).header("Origin", "https://muse.ai").send();
    let mut socket = tokio::time::timeout(Duration::from_secs(20), open)
        .await
        .map_err(|_| failed("the speech service did not answer"))?
        .map_err(|_| failed("could not reach the speech service"))?
        .into_websocket()
        .await
        .map_err(|_| failed("the speech service refused the connection"))?;
    let hello = json!({"mode": "DEFAULT", "authorization": {"accessToken": token}, "audioEncoding": "PCM_16KHZ", "model": "prod"});
    socket.send(Message::Text(hello.to_string().into())).await.map_err(failed)?;

    let mut words = Words::default();
    let mut text = String::new();
    // Audio waits in the channel until the service has accepted the session.
    let mut accepted = false;
    let mut ended = false;
    loop {
        // After the end of the audio the last words arrive quickly.
        let patience = if ended { Duration::from_secs(6) } else { Duration::from_secs(30) };
        tokio::select! {
            piece = audio.recv(), if accepted && !ended => {
                let message = match piece {
                    Some(piece) => Message::Binary(piece.into()),
                    None => {
                        ended = true;
                        Message::Text(json!({"endStream": {}}).to_string().into())
                    }
                };
                socket.send(message).await.map_err(failed)?;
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
                accepted |= reply["sessionId"] == json!(id);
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

fn listen<T>(device: &cpal::Device, config: cpal::StreamConfig, out: mpsc::UnboundedSender<Vec<u8>>) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut resample = Resample::new(config.channels, config.sample_rate);
    let mut floats = Vec::new();
    // About a tenth of a second per piece.
    let mut piece = Vec::new();
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                floats.clear();
                floats.extend(data.iter().map(|s| f32::from_sample_(*s)));
                piece.extend(resample.push(&floats));
                if piece.len() >= RATE as usize / 5 {
                    let _ = out.send(std::mem::take(&mut piece));
                }
            },
            |_| {},
            None,
        )
        .map_err(failed)
}

/// Record the default microphone until `stop` fires or is dropped. Runs on its
/// own thread: an audio stream may not move between threads. `ready` reports
/// whether the microphone opened.
pub fn record(out: mpsc::UnboundedSender<Vec<u8>>, stop: Receiver<()>, ready: tokio::sync::oneshot::Sender<Result<()>>) {
    std::thread::spawn(move || {
        let open = || -> Result<cpal::Stream> {
            let device = cpal::default_host().default_input_device().ok_or_else(|| failed("no microphone was found"))?;
            let supported = device.default_input_config().map_err(failed)?;
            let config = supported.config();
            let stream = match supported.sample_format() {
                SampleFormat::F32 => listen::<f32>(&device, config, out)?,
                SampleFormat::I16 => listen::<i16>(&device, config, out)?,
                SampleFormat::I32 => listen::<i32>(&device, config, out)?,
                SampleFormat::U16 => listen::<u16>(&device, config, out)?,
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
}
