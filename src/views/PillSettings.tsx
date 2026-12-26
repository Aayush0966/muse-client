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
  const [busy, setBusy] = useState<"toggle" | "restart" | "refresh" | null>(null);
  const [error, setError] = useState("");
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

  const runAction = async (kind: "toggle" | "restart", command: "pill_toggle" | "pill_restart") => {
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

  // Readiness rows derived from live pill_status.
  const serviceTone: BadgeTone =
    status.last_error && !status.running
      ? "bad"
      : status.running
        ? "good"
        : config.enabled
          ? "wait"
          : "off";
  const serviceBadge =
    status.last_error && !status.running
      ? "Error"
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
        ? "Visible at the top of your screen · Microphone muted."
        : "Visible at the top of your screen."
      : status.running
        ? status.muted
          ? "Running in the background, currently hidden · Microphone muted."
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
      ? "Local wake word and speech recognition ready · Echo cancellation active."
      : "Local wake word and speech recognition ready."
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
    ? "Local Kokoro text-to-speech ready."
    : status.voice_reason
      ? status.voice_reason
      : status.voice_path
        ? "Kokoro voice files detected on disk. Starts when the pill is running."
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
                  <strong>Hands-free voice (&ldquo;Hey Nova&rdquo;)</strong>
                  <span>
                    Say &ldquo;Hey Nova&rdquo; to speak to your Muse without touching the keyboard. Risky and desktop
                    actions triggered by voice always ask on the pill first.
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
