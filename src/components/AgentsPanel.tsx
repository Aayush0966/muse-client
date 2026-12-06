import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import type { Account, AgentConfig, Note } from "../types";

/**
 * Two Muses, one laptop: which plugins each account may run, what's waiting
 * in each inbox, and the notes both agents share (src-tauri/src/agents.rs).
 */
export function AgentsPanel({ accounts }: { accounts: Account[] }) {
  const [config, setConfig] = useState<AgentConfig | null>(null);
  const [notes, setNotes] = useState<Record<string, Note>>({});
  const [showNotes, setShowNotes] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setConfig(await invoke<AgentConfig>("get_agent_config"));
      setNotes(await invoke<Record<string, Note>>("get_notes"));
    } catch (e) {
      console.error("failed to read agent config", e);
    }
  }, []);

  useEffect(() => {
    void refresh();
    let unlisten: (() => void) | undefined;
    let disposed = false;
    listen("agents://changed", () => void refresh()).then((u) => {
      if (disposed) u();
      else unlisten = u;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [refresh]);

  async function toggle(account: string, plugin: string, enabled: boolean) {
    await invoke("set_plugin_enabled", { accountId: account, name: plugin, enabled }).catch(console.error);
    void refresh();
  }

  const label = (id: string) => accounts.find((a) => a.id === id)?.label ?? "Muse";
  const noteKeys = Object.keys(notes);

  return (
    <div className="section">
      <div className="section-title tabs-head">
        <span>Agents</span>
        <button className="tab-all" onClick={() => void refresh()} title="Reload plugins and notes">
          Refresh
        </button>
      </div>

      {accounts.map((a) => {
        const waiting = config?.inbox[a.id] ?? 0;
        return waiting > 0 ? (
          <div key={a.id} className="agent-inbox">
            <span>
              {waiting} handoff{waiting === 1 ? "" : "s"} for {a.label}
            </span>
            <button
              className="mini-button"
              onClick={() =>
                void invoke("clear_inbox", { accountId: a.id }).then(refresh).catch(console.error)
              }
            >
              Clear
            </button>
          </div>
        ) : null;
      })}

      <div className="section-note">Plugins each Muse may run:</div>
      {config?.plugins.length === 0 && <div className="section-note">No plugins yet.</div>}
      {config?.plugins.map((p) => (
        <div key={p.name} className="plugin-row" title={p.description}>
          <span className="plugin-name">
            {p.name}
            <span className="plugin-kind">{p.kind === "command" ? "runs a program" : "browser steps"}</span>
          </span>
          <span className="plugin-toggles">
            {accounts.slice(0, 4).map((a) => {
              const on = !(config.plugins_off[a.id] ?? []).includes(p.name);
              return (
                <label key={a.id} title={`${a.label} may run ${p.name}`}>
                  <input type="checkbox" checked={on} onChange={(e) => void toggle(a.id, p.name, e.target.checked)} />
                  {a.label.charAt(0).toUpperCase()}
                </label>
              );
            })}
          </span>
        </div>
      ))}
      {config?.plugin_errors.map((e) => (
        <div key={e} className="section-note error-note">
          {e}
        </div>
      ))}
      <div className="nav-buttons">
        <button className="mini-button" onClick={() => void invoke("open_agent_folder", { kind: "plugins" })}>
          Plugins folder
        </button>
        <button className="mini-button" onClick={() => void invoke("open_agent_folder", { kind: "skills" })}>
          Skills folder
        </button>
        <button className="mini-button" onClick={() => setShowNotes((v) => !v)}>
          Notes ({noteKeys.length})
        </button>
      </div>
      {showNotes &&
        noteKeys.map((key) => (
          <div key={key} className="note-row" title={notes[key].value}>
            <span className="note-key">{key}</span>
            <span className="note-meta">
              {notes[key].by ? label(notes[key].by!) : "you"} · {new Date(notes[key].at * 1000).toLocaleTimeString()}
            </span>
            <span className="note-value">{notes[key].value.slice(0, 160)}</span>
          </div>
        ))}
    </div>
  );
}
