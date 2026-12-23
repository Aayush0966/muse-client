// The meeting's own silent listen-only sound sink. Muse hears what the meeting
// window plays and nothing else — it never opens a microphone or speaks into
// the call, so your own microphone and speakers stay untouched. Works with
// PulseAudio and PipeWire via `pactl`.
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::mpsc;

pub(super) const HEARS: &str = "muse_meet_hears";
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
/// newest first.
fn ours(list: &str) -> Vec<String> {
    let mut ids: Vec<String> =
        list.lines().filter(|l| l.contains(OURS)).filter_map(|l| l.split_whitespace().next()).map(String::from).collect();
    ids.reverse();
    ids
}

pub(super) struct Sound;

impl Sound {
    /// Make the silent listen sink, first removing any a crash left behind.
    pub(super) async fn open() -> Result<Sound, String> {
        for id in ours(&pactl(&["list", "short", "modules"]).await?) {
            let _ = pactl(&["unload-module", &id]).await;
        }
        let speaker = pactl(&["get-default-sink"]).await.ok();
        let sound = Sound;
        pactl(&[
            "load-module",
            "module-null-sink",
            &format!("sink_name={HEARS}"),
            "sink_properties=device.description=Muse-hears",
        ])
        .await?;
        // Some systems switch to a new sink as soon as it appears.
        if let Some(name) = speaker.filter(|n| !n.is_empty()) {
            let _ = pactl(&["set-default-sink", &name]).await;
        }
        Ok(sound)
    }
}

/// Streams in `pactl list sink-inputs` that belong to the meeting window and
/// are not routed to `right`.
fn astray(list: &str, right: &str) -> Vec<String> {
    let mut found = Vec::new();
    for block in list.split("\n\n") {
        let field = |start: &str| block.lines().map(str::trim).find_map(|l| l.strip_prefix(start)).map(|v| v.trim().trim_matches('"').to_string());
        let id = block.lines().find_map(|l| l.split_once('#')).map(|(_, id)| id.trim().to_string());
        let device = field("Sink: ");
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

/// Keep the meeting window's playback on Muse's silent sink. True if moved.
pub(super) async fn keep_apart() -> bool {
    let Ok(list) = pactl(&["list", "short", "sinks"]).await else { return false };
    let Some(right) = number(&list, HEARS) else { return false };
    let Ok(list) = pactl(&["list", "sink-inputs"]).await else { return false };
    let mut moved = false;
    for id in astray(&list, &right) {
        moved |= pactl(&["move-sink-input", &id, HEARS]).await.is_ok();
    }
    moved
}

impl Drop for Sound {
    fn drop(&mut self) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_modules_go_and_newest_first() {
        let list = "1\tmodule-alsa-card\tx\n7\tmodule-null-sink\tsink_name=muse_meet_hears\n9\tmodule-null-sink\tsink_name=other";
        assert_eq!(ours(list), ["7"]);
    }

    #[test]
    fn a_stream_on_another_device_is_found() {
        let list = "Sink Input #7\n\tDriver: x\n\tSink: 2\n\tProperties:\n\t\tmuse.meeting = \"1\"\n\nSink Input #9\n\tSink: 5\n\t\tmuse.meeting = \"1\"\n\nSink Input #3\n\tSink: 1\n\t\tmedia.name = \"Other\"";
        assert_eq!(astray(list, "5"), ["7"]);
        assert_eq!(number("2\treal_sink\tx\n5\tmuse_meet_hears\tx", HEARS).as_deref(), Some("5"));
    }

    #[test]
    fn peak_measures_amplitude() {
        assert!(peak(&[0, 0x40]) > 0.49 && peak(&[0, 0]) == 0.0);
    }
}
