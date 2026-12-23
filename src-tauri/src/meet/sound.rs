// The meeting's own sound devices. Muse hears what the meeting window plays
// and nothing else, and speaks into a microphone only that window uses, so the
// user's speakers and microphone are never part of it. Works with PulseAudio
// and with PipeWire, through the same `pactl`.
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;

pub(super) const HEARS: &str = "muse_meet_hears";
const SAYS: &str = "muse_meet_says";
pub(super) const MIC: &str = "muse_meet_mic";
/// Sound streams of the meeting window carry this property.
pub(super) const MARK: &str = "muse.meeting=1";
const OURS: &str = "muse_meet_";

pub(super) fn installed(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

async fn pactl(args: &[&str]) -> Result<String, String> {
    let run = Command::new("pactl").args(args).env("LC_ALL", "C").stdin(Stdio::null()).kill_on_drop(true).output();
    let out = tokio::time::timeout(Duration::from_secs(5), run)
        .await
        .map_err(|_| "the sound system did not answer".to_string())?
        .map_err(|e| format!("could not run pactl: {e}"))?;
    if !out.status.success() {
        return Err(format!("the sound system refused: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The modules in a `pactl list short modules` that this feature loaded,
/// newest first: the microphone goes before the device it is made from.
fn ours(list: &str) -> Vec<String> {
    let mut ids: Vec<String> =
        list.lines().filter(|l| l.contains(OURS)).filter_map(|l| l.split_whitespace().next()).map(String::from).collect();
    ids.reverse();
    ids
}

pub(super) struct Sound;

impl Sound {
    /// Make the devices, first removing any a crash left behind.
    pub(super) async fn open() -> Result<Sound, String> {
        for id in ours(&pactl(&["list", "short", "modules"]).await?) {
            let _ = pactl(&["unload-module", &id]).await;
        }
        let (speaker, mic) = (pactl(&["get-default-sink"]).await.ok(), pactl(&["get-default-source"]).await.ok());
        // Dropping this on an error removes what was made so far.
        let sound = Sound;
        let load = |args: Vec<String>| async move {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            pactl(&args).await
        };
        for (name, about) in [(HEARS, "Muse-hears"), (SAYS, "Muse-says")] {
            load(vec!["load-module".into(), "module-null-sink".into(), format!("sink_name={name}"), format!("sink_properties=device.description={about}")]).await?;
        }
        load(vec![
            "load-module".into(),
            "module-remap-source".into(),
            format!("master={SAYS}.monitor"),
            format!("source_name={MIC}"),
            "source_properties=device.description=Muse".into(),
        ])
        .await?;
        // Some systems switch to a device as soon as it appears.
        if let Some(name) = speaker.filter(|n| !n.is_empty()) {
            let _ = pactl(&["set-default-sink", &name]).await;
        }
        // Chrome opens no microphone at all on a computer without one, so there
        // Muse's becomes the default. It goes away with the meeting.
        let real = mic.filter(|n| !n.is_empty() && !n.ends_with(".monitor") && !n.starts_with('@') && !n.starts_with(OURS));
        let _ = pactl(&["set-default-source", real.as_deref().unwrap_or(MIC)]).await;
        Ok(sound)
    }
}

/// The streams in a `pactl list source-outputs` (or `sink-inputs`) that are
/// the meeting window's and not on the device `right`.
fn astray(list: &str, right: &str) -> Vec<String> {
    let mut found = Vec::new();
    for block in list.split("\n\n") {
        let field = |start: &str| block.lines().map(str::trim).find_map(|l| l.strip_prefix(start)).map(|v| v.trim().trim_matches('"').to_string());
        let id = block.lines().find_map(|l| l.split_once('#')).map(|(_, id)| id.trim().to_string());
        let device = field("Source: ").or_else(|| field("Sink: "));
        if let (Some(id), Some(device), Some(_)) = (id, device, field("muse.meeting = ")) {
            if device != right {
                found.push(id);
            }
        }
    }
    found
}

/// The number of the device called `name` in a short list.
fn number(list: &str, name: &str) -> Option<String> {
    list.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|l| l.get(1) == Some(&name)).map(|l| l[0].to_string())
}

/// Put the meeting window back on Muse's devices if it (or someone using its
/// menus) picked others. The user's own microphone must never end up in the
/// call through this window. True if something had to be moved.
pub(super) async fn keep_apart() -> bool {
    let mut moved = false;
    for (devices, streams, name, to) in [("sources", "source-outputs", MIC, "move-source-output"), ("sinks", "sink-inputs", HEARS, "move-sink-input")] {
        let Ok(list) = pactl(&["list", "short", devices]).await else { continue };
        let Some(right) = number(&list, name) else { continue };
        let Ok(list) = pactl(&["list", streams]).await else { continue };
        for id in astray(&list, &right) {
            moved |= pactl(&[to, &id, name]).await.is_ok();
        }
    }
    moved
}

impl Drop for Sound {
    fn drop(&mut self) {
        // Not async: it must also work while the app is closing.
        let run = |args: &[&str]| std::process::Command::new("pactl").args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output();
        if let Ok(list) = run(&["list", "short", "modules"]) {
            for id in ours(&String::from_utf8_lossy(&list.stdout)) {
                let _ = run(&["unload-module", &id]);
            }
        }
    }
}

/// What the meeting plays, as 16 kHz mono in pieces of a tenth of a second,
/// until `out` is closed or this is dropped.
pub(super) async fn record(out: mpsc::UnboundedSender<Vec<u8>>) -> Result<(), String> {
    let mut child = Command::new("parec")
        .args(["-d", &format!("{HEARS}.monitor"), "--rate=16000", "--channels=1", "--format=s16le", "--latency-msec=60"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("could not listen to the meeting: {e}"))?;
    let mut sound = child.stdout.take().ok_or("could not listen to the meeting")?;
    loop {
        let mut piece = vec![0u8; 3200];
        sound.read_exact(&mut piece).await.map_err(|_| "the meeting's sound stopped".to_string())?;
        if out.send(piece).is_err() {
            return Ok(());
        }
    }
}

/// The loudest sample in a piece, 0 to 1.
pub(super) fn peak(piece: &[u8]) -> f32 {
    piece.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0
}

/// The file ending for a sound, or None when the bytes are not one we know.
fn ending(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [b'R', b'I', b'F', b'F', ..] => Some("wav"),
        [b'O', b'g', b'g', b'S', ..] => Some("ogg"),
        [b'f', b'L', b'a', b'C', ..] => Some("flac"),
        [b'I', b'D', b'3', ..] => Some("mp3"),
        [0xff, b, ..] if b & 0xe0 == 0xe0 => Some("mp3"),
        [0x1a, 0x45, 0xdf, 0xa3, ..] => Some("webm"),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => Some("m4a"),
        _ => None,
    }
}

async fn finish(command: &mut Command, wait: u64) -> bool {
    let run = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).status();
    matches!(tokio::time::timeout(Duration::from_secs(wait), run).await, Ok(Ok(status)) if status.success())
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn play_file(path: &Path) -> bool {
    finish(Command::new("paplay").arg("-d").arg(SAYS).arg(path), 180).await
}

/// Say a recording into the meeting. Dropping the future stops it at once.
pub(super) async fn play(folder: &Path, bytes: &[u8]) -> Result<(), String> {
    let ending = ending(bytes).ok_or("the voice came back in a form this app cannot play")?;
    let file = Scratch(folder.join(format!("say.{ending}")));
    tokio::fs::write(&file.0, bytes).await.map_err(|e| e.to_string())?;
    if matches!(ending, "wav" | "ogg" | "flac" | "mp3") && play_file(&file.0).await {
        return Ok(());
    }
    // Older systems play fewer kinds of file; ffmpeg reads them all.
    let plain = Scratch(folder.join("say-plain.wav"));
    if installed("ffmpeg") && finish(Command::new("ffmpeg").args(["-y", "-v", "error", "-i"]).arg(&file.0).arg(&plain.0), 30).await && play_file(&plain.0).await {
        return Ok(());
    }
    Err("the voice could not be played".into())
}

/// The computer's own voice, for when Muse's is not available.
pub(super) async fn plain_voice(folder: &Path, text: &str) -> Result<(), String> {
    let program = ["espeak-ng", "espeak"].into_iter().find(|p| installed(p)).ok_or("install espeak-ng for a voice that works without Muse's")?;
    let file = Scratch(folder.join("say-voice.wav"));
    // The words go in through a pipe, so they can never be read as options.
    let mut child = Command::new(program)
        .args(["--stdin", "-s", "160", "-w"])
        .arg(&file.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(text.as_bytes()).await.map_err(|e| e.to_string())?;
    }
    child.wait().await.map_err(|e| e.to_string())?;
    if play_file(&file.0).await { Ok(()) } else { Err("the voice could not be played".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_modules_go_and_the_microphone_first() {
        let list = "1\tmodule-alsa-card\tx\n7\tmodule-null-sink\tsink_name=muse_meet_says\n8\tmodule-remap-source\tmaster=muse_meet_says.monitor source_name=muse_meet_mic\n9\tmodule-null-sink\tsink_name=other";
        assert_eq!(ours(list), ["8", "7"]);
    }

    #[test]
    fn a_stream_on_another_device_is_found() {
        let list = "Source Output #7\n\tDriver: x\n\tSource: 2\n\tProperties:\n\t\tmuse.meeting = \"1\"\n\nSource Output #9\n\tSource: 5\n\t\tmuse.meeting = \"1\"\n\nSource Output #3\n\tSource: 1\n\t\tmedia.name = \"Remapped Stream\"";
        assert_eq!(astray(list, "5"), ["7"]);
        assert_eq!(number("2\treal_mic\tx\n5\tmuse_meet_mic\tx", MIC).as_deref(), Some("5"));
    }

    #[test]
    fn sounds_are_told_apart() {
        assert_eq!(ending(b"RIFF1234WAVE"), Some("wav"));
        assert_eq!(ending(&[0xff, 0xfb, 0x90, 0]), Some("mp3"));
        assert_eq!(ending(b"{\"error\":1}"), None);
        assert!(peak(&[0, 0x40]) > 0.49 && peak(&[0, 0]) == 0.0);
    }
}
