import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Mark, Page, Segmented } from "../components/bits";
import { hueFor } from "../storage";
import { useCommand } from "../hooks";
import type { Account, AgentConfig, Permission, Places, Tool, ToolInput } from "../types";

const OTHER = "\u0000other";
// Bundled groups in this order; groups you add come after.
const GROUPS = ["Web", "Code", "Files", "This computer", "Media", "Desktop"];
const rank = (group: string) => (GROUPS.indexOf(group) + GROUPS.length + 1) % (GROUPS.length + 1);

/** One input of a tool: a list to pick from wherever there is one. */
function Picker({
  input,
  value,
  places,
  currentUrl,
  onChange,
}: {
  input: ToolInput;
  value: string;
  places: Places | null;
  currentUrl: string;
  onChange: (value: string) => void;
}) {
  const [typing, setTyping] = useState(false);
  const options =
    input.type === "choice"
      ? input.options
      : input.type === "repo" || input.type === "folder"
        ? (input.type === "repo" ? (places?.repos ?? []) : (places?.folders ?? [])).map((p) => ({ label: p, value: p }))
        : null;

  if (options && !typing) {
    return (
      <label className="input">
        <span>{input.label}</span>
        <select
          className="field"
          value={value}
          onChange={(e) => {
            if (e.target.value === OTHER) {
              setTyping(true);
              onChange("");
            } else onChange(e.target.value);
          }}
        >
          <option value="" disabled>
            {places || input.type === "choice" ? "Choose…" : "Looking…"}
          </option>
          {options.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
          {input.type !== "choice" && <option value={OTHER}>Another folder…</option>}
        </select>
      </label>
    );
  }
  return (
    <label className="input">
      <span>{input.label}</span>
      <input className="field" autoFocus={typing} value={value} onChange={(e) => onChange(e.target.value)} />
      {input.type === "url" && currentUrl && value !== currentUrl && (
        <button type="button" className="button quiet small" onClick={() => onChange(currentUrl)}>
          Use current tab
        </button>
      )}
    </label>
  );
}

function ToolCard({
  tool,
  open,
  accounts,
  places,
  currentUrl,
  museName,
  activeId,
  onOpen,
  onPermission,
  onSent,
}: {
  tool: Tool;
  open: boolean;
  accounts: Account[];
  places: Places | null;
  currentUrl: string;
  museName: string;
  activeId: string;
  onOpen: (open: boolean) => void;
  onPermission: (account: string, permission: Permission) => void;
  onSent: () => void;
}) {
  // Choices and repositories start on the last one used here.
  const memory = `muse-client.tool.${tool.name}`;
  const [values, setValues] = useState<Record<string, string>>(() => {
    try {
      return JSON.parse(localStorage.getItem(memory) ?? "{}") as Record<string, string>;
    } catch {
      return {};
    }
  });
  const [output, setOutput] = useState<{ text: string; failed: boolean } | null>(null);
  const [running, setRunning] = useState(false);
  const ready = tool.inputs.every((i) => values[i.name]?.trim());

  async function run() {
    if (!ready || running) return;
    setRunning(true);
    setOutput(null);
    localStorage.setItem(memory, JSON.stringify(values));
    try {
      const params = Object.fromEntries(tool.inputs.map((i) => [i.name, values[i.name].trim()]));
      const text = await invoke<string>("run_tool", { name: tool.name, params });
      setOutput({ text: text.trim() || "Done. Nothing to show.", failed: false });
    } catch (e) {
      setOutput({ text: String(e), failed: true });
    } finally {
      setRunning(false);
    }
  }

  async function sendToChat() {
    if (!output) return;
    try {
      await invoke("send_to_chat", {
        accountId: activeId,
        text: `Result of "${tool.title}":\n${output.text.slice(0, 8000)}`,
        submit: false,
      });
      onSent();
    } catch (e) {
      setOutput({ text: `Couldn't put it in the chat: ${String(e)}`, failed: true });
    }
  }

  return (
    <article className={`tool${open ? " open" : ""}`} id={`tool-${tool.name}`}>
      <div className="tool-line">
        <button className="tool-main" onClick={() => onOpen(!open)} aria-expanded={open}>
          <strong>{tool.title}</strong>
          <span>{tool.description}</span>
        </button>
        <button
          className="button"
          disabled={running}
          onClick={() => {
            onOpen(true);
            void run();
          }}
        >
          {running ? "Running…" : "Run"}
        </button>
      </div>
      {open && (
        <div className="tool-body">
          {tool.inputs.length > 0 && (
            <div className="inputs">
              {tool.inputs.map((i) => (
                <Picker
                  key={i.name}
                  input={i}
                  value={values[i.name] ?? ""}
                  places={places}
                  currentUrl={currentUrl}
                  onChange={(v) => setValues((prev) => ({ ...prev, [i.name]: v }))}
                />
              ))}
            </div>
          )}
          {output && (
            <div className="output">
              <pre className={output.failed ? "failed" : ""}>{output.text}</pre>
              {!output.failed && (
                <div className="output-actions">
                  <button className="button small" onClick={() => void sendToChat()}>
                    Put in {museName}'s chat
                  </button>
                  <button className="button quiet small" onClick={() => void navigator.clipboard?.writeText(output.text)}>
                    Copy
                  </button>
                </div>
              )}
            </div>
          )}
          <div className="grants">
            <span className="grants-title">When a Muse wants to use this</span>
            {accounts.map((a) => (
              <div key={a.id} className="grant">
                <span>
                  <Mark name={a.label} hue={hueFor(accounts, a.id)} size={22} account={a.id} />
                  {a.label}
                </span>
                <Segmented
                  label={`${a.label} and ${tool.title}`}
                  value={tool.permissions[a.id] ?? "ask"}
                  onChange={(p) => onPermission(a.id, p)}
                  options={[
                    { value: "allow", label: "Allow" },
                    { value: "ask", label: "Ask me" },
                    { value: "off", label: "Never" },
                  ]}
                />
              </div>
            ))}
          </div>
        </div>
      )}
    </article>
  );
}

export function ToolsView({
  accounts,
  activeId,
  museName,
  currentUrl,
  focus,
  onSent,
}: {
  accounts: Account[];
  activeId: string;
  museName: string;
  currentUrl: string;
  focus: string | null;
  onSent: () => void;
}) {
  const [config, refresh] = useCommand<AgentConfig>("get_agent_config", { accounts: accounts.map((a) => a.id) }, "agents://changed");
  const [places] = useCommand<Places>("get_places");
  const [open, setOpen] = useState<string | null>(focus);
  const [query, setQuery] = useState("");
  useEffect(() => setOpen(focus), [focus]);
  const loaded = !!config;
  useEffect(() => {
    if (focus && loaded) document.getElementById(`tool-${focus}`)?.scrollIntoView({ block: "center" });
  }, [focus, loaded]);

  const q = query.trim().toLowerCase();
  const tools = (config?.plugins ?? []).filter((t) => `${t.title} ${t.description} ${t.group}`.toLowerCase().includes(q));
  const groups = [...new Set(tools.map((t) => t.group))].sort((a, b) => rank(a) - rank(b));

  return (
    <Page
      title="Tools"
      intro="Run one yourself, or decide what each Muse may run on its own."
      actions={
        <>
          <input className="field filter" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter tools" aria-label="Filter tools" />
          <button className="button quiet" onClick={() => void invoke("open_agent_folder", { kind: "plugins" })}>
            Open folder
          </button>
        </>
      }
    >
      {config?.plugin_errors.map((e) => (
        <p key={e} className="error">
          {e}
        </p>
      ))}
      {groups.map((group) => (
        <section key={group} className="group">
          <h2>{group}</h2>
          <div className="list">
            {tools
              .filter((t) => t.group === group)
              .map((tool) => (
                <ToolCard
                  key={tool.name}
                  tool={tool}
                  open={open === tool.name}
                  accounts={accounts}
                  places={places}
                  currentUrl={currentUrl}
                  museName={museName}
                  activeId={activeId}
                  onOpen={(o) => setOpen(o ? tool.name : null)}
                  onPermission={(accountId, permission) =>
                    void invoke("set_permission", { accountId, name: tool.name, permission }).then(refresh).catch(console.error)
                  }
                  onSent={onSent}
                />
              ))}
          </div>
        </section>
      ))}
      {!config && <p className="empty">Reading your tools…</p>}
      {config && tools.length === 0 && <p className="empty">No tool matches “{query}”.</p>}
    </Page>
  );
}
