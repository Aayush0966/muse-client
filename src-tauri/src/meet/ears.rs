// Turns the meeting's sound into lines of text. Nothing is sent anywhere
// while the meeting is silent: a session with the speech service opens at the
// first sound and closes when it has been quiet for a while.
use std::collections::VecDeque;
use std::future::Future;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use super::sound::peak;

/// Quieter than this is silence.
const LOUD: f32 = 0.01;
/// A pause this long ends a line.
const PAUSE: Duration = Duration::from_millis(1200);
/// The service gives up on a session that hears nothing for 30 s.
const QUIET: Duration = Duration::from_secs(20);
/// Sessions are renewed at a pause after this long, or at the latest after LAST.
const OLD: Duration = Duration::from_secs(240);
const LAST: Duration = Duration::from_secs(290);

pub(super) enum Heard {
    /// The line still being said.
    Now(String),
    /// A finished line.
    Line(String),
    /// Words are being lost, and why.
    Trouble(String),
}

/// What of `text` was not reported yet, given how many characters were.
fn rest(text: &str, reported: usize) -> String {
    text.chars().skip(reported).collect::<String>().trim().to_string()
}

/// Listen to `sound` until it closes. `start` runs one session with the speech
/// service: it takes the audio and reports the whole text each time it grows.
pub(super) async fn listen<S, F>(mut sound: UnboundedReceiver<Vec<u8>>, start: S, mut tell: impl FnMut(Heard))
where
    S: Fn(UnboundedReceiver<Vec<u8>>, UnboundedSender<String>) -> F,
    F: Future<Output = Result<String, String>>,
{
    // The moment before the first loud piece holds the start of a word.
    let mut before: VecDeque<Vec<u8>> = VecDeque::new();
    let mut troubles = 0u32;
    loop {
        let Some(piece) = sound.recv().await else { return };
        let starts = peak(&piece) > LOUD;
        before.push_back(piece);
        if !starts {
            if before.len() > 5 {
                before.pop_front();
            }
            continue;
        }
        let (send, audio) = mpsc::unbounded_channel();
        let (say, mut words) = mpsc::unbounded_channel();
        for piece in before.drain(..) {
            let _ = send.send(piece);
        }
        let mut send = Some(send);
        let mut session = std::pin::pin!(start(audio, say));
        let opened = Instant::now();
        let (mut loud, mut changed) = (opened, opened);
        let mut text = String::new();
        let mut reported = 0;
        let end = loop {
            tokio::select! {
                end = &mut session => break end,
                Some(now) = words.recv() => {
                    if now != text {
                        changed = Instant::now();
                        text = now;
                        tell(Heard::Now(rest(&text, reported)));
                    }
                }
                piece = sound.recv(), if send.is_some() => {
                    let Some(piece) = piece else { send = None; continue };
                    if peak(&piece) > LOUD {
                        loud = Instant::now();
                    }
                    if let Some(send) = &send {
                        let _ = send.send(piece);
                    }
                    let quiet = loud.elapsed();
                    if quiet >= PAUSE && changed.elapsed() >= PAUSE {
                        let line = rest(&text, reported);
                        if !line.is_empty() {
                            reported = text.chars().count();
                            tell(Heard::Line(line));
                        }
                    }
                    if quiet >= QUIET || opened.elapsed() >= LAST || (opened.elapsed() >= OLD && quiet >= PAUSE) {
                        send = None;
                    }
                }
            }
        };
        while let Ok(now) = words.try_recv() {
            text = now;
        }
        if let Ok(last) = &end {
            if !last.is_empty() {
                text = last.clone();
            }
        }
        let line = rest(&text, reported);
        if !line.is_empty() {
            tell(Heard::Line(line));
        }
        match end {
            Ok(_) => troubles = 0,
            Err(error) => {
                troubles += 1;
                tell(Heard::Trouble(error));
                tokio::time::sleep(Duration::from_secs(1 << troubles.min(5))).await;
                // What was said meanwhile is lost; do not answer it late.
                while sound.try_recv().is_ok() {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn piece(value: i16) -> Vec<u8> {
        value.to_le_bytes().repeat(1600)
    }

    #[tokio::test]
    async fn pauses_make_lines_and_silence_is_not_sent() {
        let (send, sound) = mpsc::unbounded_channel();
        let sessions = Arc::new(Mutex::new(Vec::new()));
        let seen = sessions.clone();
        // A stand-in service: "one" at the first loud piece after a pause, and so on.
        let start = move |mut audio: UnboundedReceiver<Vec<u8>>, say: UnboundedSender<String>| {
            let seen = seen.clone();
            async move {
                let (mut text, mut was, mut got) = (String::new(), false, 0);
                while let Some(p) = audio.recv().await {
                    got += 1;
                    let loud = peak(&p) > LOUD;
                    if loud && !was {
                        text = format!("{text} word").trim().to_string();
                        let _ = say.send(text.clone());
                    }
                    was = loud;
                }
                seen.lock().unwrap().push(got);
                Ok(text + " end")
            }
        };
        let feed = async move {
            for _ in 0..20 {
                send.send(piece(0)).unwrap();
            }
            for part in 0..2 {
                for i in 0..(if part == 0 { 22 } else { 3 }) {
                    send.send(piece(if i < 3 { 9000 } else { 0 })).unwrap();
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
            }
        };
        let mut lines = Vec::new();
        let ears = listen(sound, start, |h| {
            if let Heard::Line(l) = h {
                lines.push(l)
            }
        });
        tokio::join!(feed, ears);
        assert_eq!(lines, ["word", "word end"]);
        // Of the 20 silent pieces, only the moment before the words went out.
        assert_eq!(*sessions.lock().unwrap(), [25 + 5]);
    }

    #[tokio::test]
    async fn trouble_is_told_and_listening_goes_on() {
        let (send, sound) = mpsc::unbounded_channel();
        send.send(piece(9000)).unwrap();
        drop(send);
        let mut told = Vec::new();
        listen(sound, |_a, _s| async { Err::<String, _>("no".to_string()) }, |h| {
            if let Heard::Trouble(t) = h {
                told.push(t)
            }
        })
        .await;
        assert_eq!(told, ["no"]);
    }
}
