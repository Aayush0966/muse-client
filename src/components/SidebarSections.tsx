import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { UPDATE_REPO } from "../storage";
import type { AttachedFile } from "../types";

/** Which skills an account may use (handed to its agent through /skills). */
export function SkillsPanel({
  accountLabel,
  skills,
  enabled,
  onToggle,
  onAdd,
  onRemove,
}: {
  accountLabel: string;
  skills: string[];
  enabled: string[];
  onToggle: (skill: string) => void;
  onAdd: (skill: string) => void;
  onRemove: (skill: string) => void;
}) {
  const [draft, setDraft] = useState("");
  const add = () => {
    const name = draft.trim();
    if (!name || skills.includes(name)) return;
    onAdd(name);
    setDraft("");
  };
  return (
    <div className="section">
      <div className="section-title">Skills — {accountLabel}</div>
      {skills.length === 0 && (
        <div className="section-note">
          No skills yet. Add a name; a matching .md file in the skills folder becomes its text.
        </div>
      )}
      {skills.map((skill) => (
        <label key={skill} className="skill-row">
          <input type="checkbox" checked={enabled.includes(skill)} onChange={() => onToggle(skill)} />
          <span className="skill-name">{skill}</span>
          <button
            className="skill-remove"
            onClick={(e) => {
              e.preventDefault();
              onRemove(skill);
            }}
            title="Remove skill"
          >
            ×
          </button>
        </label>
      ))}
      <div className="skill-add">
        <input
          className="text-input"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") add();
          }}
          placeholder="Add a skill…"
        />
        <button className="mini-button" onClick={add}>
          Add
        </button>
      </div>
    </div>
  );
}

/** Address bar for the tab on screen. From the chat, a site opens in a new tab. */
export function NavigatePanel({ activeId, shownTabId }: { activeId: string; shownTabId: string }) {
  const [url, setUrl] = useState("");
  const inChat = shownTabId === activeId;
  async function go() {
    const target = url.trim();
    if (!target) return;
    try {
      if (inChat) await invoke("open_tab", { accountId: activeId, url: target, show: true });
      else await invoke("browser_navigate", { id: shownTabId, url: target });
      setUrl("");
    } catch (e) {
      console.error("navigate failed", e);
    }
  }
  const act = (cmd: string) => void invoke(cmd, { id: shownTabId }).catch(console.error);
  return (
    <div className="section">
      <div className="section-title">Navigate</div>
      <div className="nav-row">
        <input
          className="text-input"
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void go();
          }}
          placeholder={inChat ? "Open a site in a new tab…" : "Go to…"}
        />
        <button className="mini-button" onClick={() => void go()}>
          Go
        </button>
      </div>
      <div className="nav-buttons">
        <button className="mini-button" onClick={() => act("browser_back")}>
          ← Back
        </button>
        <button className="mini-button" onClick={() => act("browser_forward")}>
          Forward →
        </button>
        <button className="mini-button" onClick={() => act("browser_reload")}>
          Reload
        </button>
        {!inChat && (
          <button
            className="mini-button"
            onClick={() => void invoke("close_tab", { tabId: shownTabId }).catch(console.error)}
          >
            Close tab
          </button>
        )}
      </div>
    </div>
  );
}

/** Run one local program. It stops after 60 seconds and never freezes the app. */
export function ToolsPanel() {
  const [cmd, setCmd] = useState("");
  const [out, setOut] = useState("");
  const [running, setRunning] = useState(false);
  async function run() {
    const parts = cmd.trim().split(/\s+/).filter(Boolean);
    if (parts.length === 0 || running) return;
    setRunning(true);
    setOut("Running…");
    try {
      const result = await invoke<string>("run_command", { program: parts[0], args: parts.slice(1) });
      setOut(result || "(no output)");
    } catch (e) {
      setOut(String(e));
    } finally {
      setRunning(false);
    }
  }
  return (
    <div className="section">
      <div className="section-title">Tools — run a command</div>
      <div className="nav-row">
        <input
          className="text-input"
          value={cmd}
          onChange={(e) => setCmd(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void run();
          }}
          placeholder="e.g. ls ~/work"
        />
        <button className="mini-button" disabled={running} onClick={() => void run()}>
          Run
        </button>
      </div>
      {out && <pre className="tool-out">{out}</pre>}
    </div>
  );
}

export function AttachedPanel({
  files,
  onRemove,
}: {
  files: AttachedFile[];
  onRemove: (path: string) => void;
}) {
  return (
    <div className="section">
      <div className="section-title">Attached files</div>
      <div className="section-note">Drop files anywhere on the window to attach them.</div>
      {files.length === 0 && <div className="section-note">Nothing attached yet.</div>}
      {files.map((f) => (
        <div key={f.path} className="attached-row" title={f.path}>
          <span
            className="attached-name"
            onClick={() => navigator.clipboard?.writeText(f.path).catch(() => {})}
            title="Click to copy the full path"
          >
            {f.name}
          </span>
          <button className="skill-remove" onClick={() => onRemove(f.path)} title="Remove">
            ×
          </button>
        </div>
      ))}
    </div>
  );
}

export function UpdatesPanel() {
  const [status, setStatus] = useState("");
  async function check() {
    setStatus("Checking…");
    try {
      const current = await getVersion();
      const res = await fetch(`https://api.github.com/repos/${UPDATE_REPO}/releases/latest`);
      const data = res.ok ? ((await res.json()) as { tag_name?: unknown }) : {};
      const latest = String(data.tag_name ?? "").replace(/^v/, "");
      if (!latest) setStatus("No releases found yet.");
      else if (latest === current) setStatus(`Up to date (v${current}).`);
      else setStatus(`Update available: v${latest} (you have v${current}).`);
    } catch {
      setStatus("Could not check (offline?).");
    }
  }
  return (
    <div className="section">
      <div className="section-title">Updates</div>
      <button className="mini-button" onClick={() => void check()}>
        Check for updates
      </button>
      {status && <div className="section-note">{status}</div>}
    </div>
  );
}
