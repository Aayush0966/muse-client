import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { Segmented, Switch } from "../components/bits";
import { useTauriEvent } from "../hooks";
import type { PillConfig, PillPace, PillStatus, PillVoice } from "../types";

type BadgeTone = "good" | "wait" | "bad" | "off";

const AWAKE_PRESETS = [15, 30, 60] as const;

function platformLabel(platform: string): string {
  switch (platform.toLowerCase()) {
    case "macos":
    case "darwin":
      return "macOS";
    case "windows":
      return "Windows";
    case "linux":
      return "Linux";
    default:
      return platform || "this platform";
  }
}

function ReadinessRow({
  title,
  detail,
  path,
  error,
  badge,
  tone,
}: {
  title: string;
  detail: string;
  path?: string | null;
  error?: string | null;
  badge: string;
  tone: BadgeTone;
}) {
  return (
    <article className="item">
      <div className="item-text">
        <strong>{title}</strong>
        <span>{detail}</span>
        {path && <code className="pill-path">{path}</code>}
        {error && <em className="error">{error}</em>}
      </div>
      <span className={`pill-badge${tone !== "off" ? ` ${tone}` : ""}`}>{badge}</span>
    </article>
  );
}

/** Settings for the top-of-screen Wayland pill and local voice loop (pill.rs). */
export function PillSettings() {
  const [status, setStatus] = useState<PillStatus | null>(null);
  const [busy, setBusy] = useState<"toggle" | "restart" | "refresh" | "kws" | "mute" | null>(null);
  const [error, setError] = useState("");
  const [nowMs, setNowMs] = useState(() => Date.now());
  const reqId = useRef(0);

  const refresh = useCallback(async () => {
    const seq = ++reqId.current;
    try {
      const next = await invoke<PillStatus>("pill_status");
      if (seq === reqId.current) {
        setStatus(next);
        setError("");
      }
    } catch (e) {
      if (seq === reqId.current) setError(String(e));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useTauriEvent("pill://changed", () => void refresh());

  useEffect(() => {
    if (!status?.snooze_until_ms) return;
    setNowMs(Date.now());
    const id = window.setInterval(() => setNowMs(Date.now()), 15_000);
    return () => window.clearInterval(id);
  }, [status?.snooze_until_ms]);

  const save = async (patch: Partial<PillConfig>) => {
    if (!status) return;
    const seq = ++reqId.current;
    const config: PillConfig = { ...status.config, ...patch };
    setError("");
    setStatus((prev) => (prev ? { ...prev, config } : prev));
    try {
      const updated = await invoke<PillStatus>("pill_config_set", { config });
      if (seq === reqId.current) setStatus(updated);
    } catch (e) {
      if (seq === reqId.current) {
        setError(String(e));
        void refresh();
      }
    }
  };

  const runAction = async (
    kind: "toggle" | "restart" | "kws",
    command: "pill_toggle" | "pill_restart" | "pill_download_kws",
  ) => {
    if (busy) return;
    const seq = ++reqId.current;
    setBusy(kind);
    setError("");
    try {
      const updated = await invoke<PillStatus>(command);
      if (seq === reqId.current) setStatus(updated);
    } catch (e) {
      if (seq === reqId.current) {
        setError(String(e));
        void refresh();
      }
    } finally {
      setBusy(null);
    }
  };

  const setMute = async (muted: boolean, snoozeSecs: number | null = null) => {
    if (busy) return;
    const seq = ++reqId.current;
    setBusy("mute");
    setError("");
    try {
      const updated = await invoke<PillStatus>("pill_set_mute", { muted, snoozeSecs });
      if (seq === reqId.current) {
        setStatus(updated);
        setNowMs(Date.now());
      }
    } catch (e) {
      if (seq === reqId.current) {
        setError(String(e));
        void refresh();
      }
    } finally {
      setBusy(null);
    }
  };

  const manualRefresh = async () => {
    if (busy) return;
    setBusy("refresh");
    try {
      await refresh();
    } finally {
      setBusy(null);
    }
  };

  if (!status) {
    if (!error) return null;
    return (
      <section className="group">
        <h2>Top pill &amp; Voice</h2>
        <div className="list">
          <article className="item">
            <div className="item-text">
              <strong>Could not read pill status</strong>
              <em className="error">{error}</em>
            </div>
            <button type="button" className="button small" onClick={() => void manualRefresh()}>
              Retry
            </button>
          </article>
        </div>
      </section>
    );
  }

  // Non-Linux platforms: calm explanation instead of broken Wayland toggles.
  if (status.platform.toLowerCase() !== "linux") {
    return (
      <section className="group">
        <h2>Top pill &amp; Voice</h2>
        <div className="list">
          <article className="item">
            <div className="item-text">
              <strong>Linux Wayland only</strong>
              <span>
                The top-of-screen pill needs Linux with a Wayland compositor and GTK4 Layer Shell. On{" "}
                {platformLabel(status.platform)}, Muse still works from the main window and Quick ask.
              </span>
            </div>
            <span className="pill-badge">Linux Wayland</span>
          </article>
        </div>
      </section>
    );
  }

  const { config } = status;

  const awakeOptions: { value: string; label: string }[] = AWAKE_PRESETS.map((secs) => ({
    value: String(secs),
    label: `${secs}s`,
  }));
  if (!AWAKE_PRESETS.some((secs) => secs === config.awake_secs)) {
    awakeOptions.push({ value: String(config.awake_secs), label: `${config.awake_secs}s` });
  }

  const snoozeMins =
    status.muted && status.snooze_until_ms && status.snooze_until_ms > nowMs
      ? Math.max(1, Math.ceil((status.snooze_until_ms - nowMs) / 60_000))
      : null;
  const muteNote = status.muted
    ? snoozeMins !== null
      ? `Mic snoozed (${snoozeMins} min left).`
      : "Microphone muted."
    : "";

  // Readiness rows derived from live pill_status.
  const serviceTone: BadgeTone =
    status.last_error && !status.running
      ? "bad"
      : status.running && status.muted
        ? "wait"
        : status.running
          ? "good"
          : config.enabled
            ? "wait"
            : "off";
  const serviceBadge =
    status.last_error && !status.running
      ? "Error"
      : status.running && status.muted
        ? snoozeMins !== null
          ? `Snoozed (${snoozeMins}m)`
          : "Muted"
        : status.running && status.visible
          ? "Running"
          : status.running
            ? "Hidden"
            : config.enabled
              ? "Stopped"
              : "Off";
  const serviceDetail =
    status.running && status.visible
      ? status.muted
        ? `Visible at the top of your screen · ${muteNote}`
        : "Visible at the top of your screen."
      : status.running
        ? config.auto_hide && config.voice_enabled
          ? status.muted
            ? `Hidden in the background · ${muteNote}`
            : 'Hidden — listening silently in the background for "Hey Nova".'
          : status.muted
            ? `Running in the background, currently hidden · ${muteNote}`
            : "Running in the background, currently hidden."
        : !status.supported
          ? "Waiting for Wayland and GTK4 Layer Shell."
          : config.enabled
            ? "Not currently running. Use Show pill or Restart pill to start it."
            : "Turn on Top-of-screen pill to launch it.";

  const waylandReady = status.wayland && !!status.layer_shell && !!status.python3;
  const waylandMissing: string[] = [];
  if (!status.wayland) waylandMissing.push("Wayland session not detected");
  if (!status.layer_shell) waylandMissing.push("libgtk4-layer-shell.so not found");
  if (!status.python3) waylandMissing.push("python3 not found");
  const waylandPath = [status.layer_shell, status.python3].filter(Boolean).join(" · ") || null;

  const kwsDownloading = status.kws_downloading;
  const kwsActiveDownload = !!kwsDownloading && !kwsDownloading.error;
  const kwsPct =
    kwsDownloading?.progress !== null && kwsDownloading?.progress !== undefined
      ? Math.round(Math.max(0, Math.min(1, kwsDownloading.progress)) * 100)
      : null;

  const earsTone: BadgeTone = status.ears_ready
    ? "good"
    : status.ears_reason
      ? config.voice_enabled && status.running
        ? "bad"
        : "wait"
      : status.ears_path
        ? "wait"
        : "off";
  const earsBadge = status.ears_ready
    ? "Ready"
    : status.ears_reason
      ? "Unavailable"
      : status.ears_path
        ? "Found"
        : "Not found";
  const earsDetail = status.ears_ready
    ? status.echo_cancel_ready
      ? "Local speech recognition ready (loads on wake when tiny wake model is active) · Echo cancellation active."
      : "Local speech recognition ready (loads on wake when tiny wake model is active)."
    : status.ears_reason
      ? status.ears_reason
      : status.ears_path
        ? "Nemotron model detected on disk. Starts when the pill is running."
        : "Optional. Install Nemotron ears in ~/.local/share/nova/ears or ~/work/tools/scribe for hands-free voice.";

  const voiceTone: BadgeTone = status.voice_ready
    ? "good"
    : status.voice_reason
      ? config.voice_enabled && status.running
        ? "bad"
        : "wait"
      : status.voice_path
        ? "wait"
        : "off";
  const voiceBadge = status.voice_ready
    ? "Ready"
    : status.voice_reason
      ? "Unavailable"
      : status.voice_path
        ? "Found"
        : "Not found";
  const voiceDetail = status.voice_ready
    ? "Local Kokoro text-to-speech ready (loads on wake, unloads on sleep)."
    : status.voice_reason
      ? status.voice_reason
      : status.voice_path
        ? "Kokoro voice files detected on disk. Starts when the pill wakes."
        : "Optional. Add Kokoro voices in ~/.local/share/nova/voices for spoken replies.";

  return (
    <>
      <section className="group">
        <h2>Top pill &amp; Voice</h2>
        <div className="list">
          {!status.supported ? (
            <article className="item">
              <div className="item-text">
                <strong>Linux Wayland &amp; GTK4 Layer Shell required</strong>
                <span>
                  {!status.wayland
                    ? "This session is not running on Wayland. Switch to a Wayland compositor (such as Hyprland or Sway) to use the top-of-screen pill."
                    : "Install Python 3 and gtk4-layer-shell (libgtk4-layer-shell.so) so the pill can dock at the top of your screen."}
                </span>
              </div>
              <span className="pill-badge wait">Unavailable</span>
            </article>
          ) : (
            <>
              <article className="item">
                <div className="item-text">
                  <strong>Top-of-screen pill</strong>
                  <span>
                    A slim bar at the top edge of your screen for quick prompts, live Muse status, and one-tap approvals.
                  </span>
                </div>
                <Switch
                  on={config.enabled}
                  onChange={(enabled) => void save({ enabled })}
                  label="Top-of-screen pill"
                />
              </article>

              <article className="item">
                <div className="item-text">
                  <strong>Pill controls</strong>
                  <span>{serviceDetail}</span>
                  {status.last_error && <em className="error">{status.last_error}</em>}
                </div>
                <div className="pill-actions">
                  {status.muted ? (
                    <button
                      type="button"
                      className="button primary small"
                      disabled={busy !== null}
                      onClick={() => void setMute(false, null)}
                    >
                      {busy === "mute" ? "Unmuting…" : "Unmute mic"}
                    </button>
                  ) : (
                    status.running &&
                    config.voice_enabled && (
                      <button
                        type="button"
                        className="button quiet small"
                        disabled={busy !== null}
                        onClick={() => void setMute(true, 900)}
                      >
                        {busy === "mute" ? "Snoozing…" : "Snooze 15m"}
                      </button>
                    )
                  )}
                  <button
                    type="button"
                    className="button small"
                    disabled={busy !== null}
                    onClick={() => void runAction("toggle", "pill_toggle")}
                  >
                    {busy === "toggle"
                      ? "Working…"
                      : status.running && status.visible
                        ? "Hide pill"
                        : "Show pill"}
                  </button>
                  <button
                    type="button"
                    className="button quiet small"
                    disabled={busy !== null || !config.enabled}
                    onClick={() => void runAction("restart", "pill_restart")}
                  >
                    {busy === "restart" ? "Restarting…" : "Restart pill"}
                  </button>
                </div>
              </article>

              <article className="item">
                <div className="item-text">
                  <strong>Hide pill until wake word (&ldquo;Hey Nova&rdquo;)</strong>
                  <span>
                    Stays hidden while listening silently in the background for &ldquo;Hey Nova&rdquo;, appears when
                    woken or needed, and hides again when a session goes to sleep.
                  </span>
                </div>
                <Switch
                  on={config.auto_hide}
                  onChange={(auto_hide) => void save({ auto_hide })}
                  label='Hide pill until wake word ("Hey Nova")'
                />
              </article>

              <article className="item">
                <div className="item-text">
                  <strong>Hands-free voice (&ldquo;Hey Nova&rdquo;)</strong>
                  <span>
                    Say &ldquo;Hey Nova&rdquo; to speak in a dedicated pill chat without touching the keyboard. Under
                    full access, non-destructive actions run automatically while showing the exact command on the pill;
                    destructive or breaking actions always ask first.
                  </span>
                  {!status.ears_ready && status.ears_reason && <em>{status.ears_reason}</em>}
                </div>
                <Switch
                  on={config.voice_enabled}
                  onChange={(voice_enabled) => void save({ voice_enabled })}
                  label='Hands-free voice ("Hey Nova")'
                />
              </article>

              <article className="item">
                <div className="item-text">
                  <strong>Stay awake</strong>
                  <span>How long the pill keeps listening for follow-ups after a reply.</span>
                </div>
                <Segmented
                  label="Stay awake duration"
                  value={String(config.awake_secs)}
                  options={awakeOptions}
                  onChange={(val) => void save({ awake_secs: Number(val) })}
                />
              </article>

              <article className="item">
                <div className="item-text">
                  <strong>Spoken voice</strong>
                  <span>Local Kokoro voice used to read replies aloud.</span>
                  {!status.voice_ready && status.voice_reason && <em>{status.voice_reason}</em>}
                </div>
                <Segmented<PillVoice>
                  label="Spoken voice"
                  value={config.voice}
                  options={[
                    { value: "Heart", label: "Heart" },
                    { value: "Michael", label: "Michael" },
                  ]}
                  onChange={(voice) => void save({ voice })}
                />
              </article>

              <article className="item">
                <div className="item-text">
                  <strong>Speech pace</strong>
                  <span>How fast spoken replies are read aloud.</span>
                </div>
                <Segmented
                  label="Speech pace"
                  value={String(config.pace)}
                  options={[
                    { value: "0", label: "Slow" },
                    { value: "1", label: "Normal" },
                    { value: "2", label: "Fast" },
                  ]}
                  onChange={(val) => void save({ pace: Number(val) as PillPace })}
                />
              </article>

              <article className="item">
                <div className="item-text">
                  <strong>Reduced motion</strong>
                  <span>Tone down pill animations and waveform motion.</span>
                </div>
                <Switch
                  on={config.reduced_motion}
                  onChange={(reduced_motion) => void save({ reduced_motion })}
                  label="Reduced motion"
                />
              </article>
            </>
          )}
        </div>
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
      </section>

      <section className="group">
        <h2>
          Readiness
          <button
            type="button"
            className="button quiet small"
            disabled={busy !== null}
            onClick={() => void manualRefresh()}
          >
            {busy === "refresh" ? "Checking…" : "Refresh"}
          </button>
        </h2>
        <div className="list">
          <ReadinessRow
            title="Pill status"
            detail={serviceDetail}
            error={status.last_error}
            badge={serviceBadge}
            tone={serviceTone}
          />
          <ReadinessRow
            title="Linux Wayland & GTK4 Layer Shell"
            detail={
              waylandReady
                ? "Wayland session, Python 3, and GTK4 Layer Shell are ready."
                : waylandMissing.join(" · ")
            }
            path={waylandPath}
            badge={waylandReady ? "Ready" : "Missing"}
            tone={waylandReady ? "good" : "bad"}
          />

          {kwsActiveDownload && kwsDownloading ? (
            <article className="item">
              <div className="item-text">
                <strong>
                  {`Downloading tiny wake model…${kwsPct !== null ? ` ${kwsPct}%` : ""}`}
                </strong>
                <span>{kwsDownloading.status || "Downloading 3.3M wake-word spotter (~15 MB)…"}</span>
                <div
                  className={`meter-track pill-progress${kwsPct === null ? " indeterminate" : ""}`}
                  role="progressbar"
                  aria-label="Downloading tiny wake model"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={kwsPct ?? undefined}
                >
                  <div style={{ width: kwsPct !== null ? `${kwsPct}%` : "35%" }} />
                </div>
              </div>
              <span className="pill-badge wait">Downloading</span>
            </article>
          ) : kwsDownloading?.error ? (
            <article className="item">
              <div className="item-text">
                <strong>Tiny wake model (~30 MB idle)</strong>
                <span>Download failed for the 3.3M wake-word spotter.</span>
                <em className="error">{kwsDownloading.error}</em>
              </div>
              <button
                type="button"
                className="button small"
                disabled={busy !== null}
                onClick={() => void runAction("kws", "pill_download_kws")}
              >
                {busy === "kws" ? "Starting…" : "Retry download"}
              </button>
            </article>
          ) : status.kws_ready ? (
            <ReadinessRow
              title="Tiny wake model (~30 MB idle)"
              detail='3.3M wake-word spotter active for "Hey Nova". Nemotron ASR and Kokoro voice load only on wake and unload on sleep.'
              path={status.kws_path}
              badge="~30 MB idle"
              tone="good"
            />
          ) : (
            <article className="item">
              <div className="item-text">
                <strong>Tiny wake model (~30 MB idle)</strong>
                <span>
                  Download the 3.3M sherpa-onnx wake-word spotter (~15 MB) so idle RAM drops from ~700 MB to ~30 MB
                  while Nemotron loads only when woken.
                </span>
                {status.kws_path && <code className="pill-path">{status.kws_path}</code>}
              </div>
              <button
                type="button"
                className="button primary small"
                disabled={busy !== null}
                onClick={() => void runAction("kws", "pill_download_kws")}
              >
                {busy === "kws" ? "Starting…" : "Download tiny wake model (~15 MB)"}
              </button>
            </article>
          )}

          <ReadinessRow
            title="Nemotron ears"
            detail={earsDetail}
            path={status.ears_path}
            badge={earsBadge}
            tone={earsTone}
          />
          <ReadinessRow
            title="Kokoro voice"
            detail={voiceDetail}
            path={status.voice_path}
            badge={voiceBadge}
            tone={voiceTone}
          />
        </div>
      </section>
    </>
  );
}
