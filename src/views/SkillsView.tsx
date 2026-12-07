import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type CSSProperties } from "react";
import { Page, Segmented, Switch } from "../components/bits";
import { useCommand } from "../hooks";
import { hueFor } from "../storage";
import type { Account, LightStatus, Skill } from "../types";

// Must match `package` in src-tauri/src/agents.rs.
const folderFor = (name: string) => `muse-client-${name.toLowerCase().replace(/[^a-z0-9]/g, "-")}`;

/** Repositories whose skills change how a Muse talks or works. */
const STYLE_SOURCES = ["JuliusBrussee/caveman", "DietrichGebert/ponytail", "blader/humanizer", "mattpocock/skills"];

export function SkillsView({ accounts, activeId }: { accounts: Account[]; activeId: string }) {
  const [who, setWho] = useState(activeId);
  const accountId = accounts.some((a) => a.id === who) ? who : activeId;
  const [skills, refresh] = useCommand<Skill[]>("get_skills", { accountId });
  const [status, setStatus] = useState<{ name: string; text: string } | null>(null);
  const label = accounts.find((a) => a.id === accountId)?.label ?? "Muse";
  /** Skill folders on the Muse computer; null when it can't be reached. */
  const [onMuse, setOnMuse] = useState<string[] | null>(null);
  const [adding, setAdding] = useState("");

  useEffect(() => {
    let stale = false;
    setOnMuse(null);
    void (async () => {
      const [status] = await invoke<LightStatus[]>("light_status", { accounts: [accountId] });
      if (!status?.signed_in) return;
      const names = await invoke<string[]>("muse_skills", { account: accountId });
      if (!stale) setOnMuse(names);
    })().catch(console.error);
    return () => {
      stale = true;
    };
  }, [accountId]);

  async function copy(skill: Skill, remove: boolean) {
    setStatus({ name: skill.name, text: remove ? "Removing…" : "Adding…" });
    try {
      await invoke(remove ? "muse_skill_remove" : "muse_skill_add", { account: accountId, name: skill.name });
      const folder = folderFor(skill.name);
      setOnMuse((names) => names && (remove ? names.filter((n) => n !== folder) : [...new Set([...names, folder])]));
      setStatus(null);
      return true;
    } catch (e) {
      setStatus({ name: skill.name, text: String(e) });
      return false;
    }
  }

  async function addAll() {
    const wanted = (skills ?? []).filter((s) => s.enabled && !onMuse?.includes(folderFor(s.name)));
    for (const [i, skill] of wanted.entries()) {
      setAdding(`Adding ${i + 1} of ${wanted.length}…`);
      if (!(await copy(skill, false))) break;
    }
    setAdding("");
  }

  async function toggle(name: string, enabled: boolean) {
    await invoke("set_skill_enabled", { accountId, name, enabled }).catch(console.error);
    await invoke("set_account_skills", { id: accountId }).catch(console.error);
    await refresh();
  }

  async function teach(skill: Skill) {
    setStatus({ name: skill.name, text: "Sending…" });
    try {
      // A skill already on the Muse computer only needs pointing at. One with
      // several files is copied there first, where that is possible.
      const folder = folderFor(skill.name);
      const there = onMuse?.includes(folder) || (!!onMuse && skill.files.length > 0 && (await copy(skill, false)));
      const text = there
        ? `Read .agents/skills/${folder}/SKILL.md in your files and follow it from now on.`
        : `Please follow this from now on.\n\n${skill.content}`;
      await invoke("send_to_chat", { accountId, text, submit: true });
      setStatus({ name: skill.name, text: "Sent" });
    } catch (e) {
      setStatus({ name: skill.name, text: String(e) });
    }
  }

  const styles = (s: Skill) => !!s.source && STYLE_SOURCES.includes(s.source);
  const groups = [
    { title: "Ways of working", skills: (skills ?? []).filter(styles) },
    { title: "Everyday", skills: (skills ?? []).filter((s) => !s.source) },
    { title: "How-to, from GitHub", skills: (skills ?? []).filter((s) => s.source && !styles(s)) },
  ].filter((g) => g.skills.length > 0);

  return (
    <Page
      title="Skills"
      intro="Instructions a Muse can pick up. Switched-on skills are offered through the bridge; Send puts one into the chat; Add copies one onto Muse's own computer."
      actions={
        <>
        {onMuse && (
          <button className="button" disabled={!!adding} onClick={() => void addAll()}>
            {adding || "Add all to Muse"}
          </button>
        )}
        <button className="button quiet" onClick={() => void invoke("open_agent_folder", { kind: "skills" })}>
          Open folder
        </button>
        </>
      }
    >
      <Segmented
        label="Which Muse"
        value={accountId}
        onChange={setWho}
        options={accounts.map((a) => ({
          value: a.id,
          label: (
            <>
              <span className="swatch" style={{ "--hue": hueFor(accounts, a.id) } as CSSProperties} />
              {a.label}
            </>
          ),
        }))}
      />
      {groups.map((group) => (
      <section key={group.title} className="group">
      <h2>{group.title}</h2>
      <div className="list">
        {group.skills.map((s) => (
          <article key={s.name} className="item">
            <div className="item-text">
              <strong>{s.title}</strong>
              <span>{s.description}</span>
              {s.source && <em>github.com/{s.source}</em>}
              {status?.name === s.name && <em>{status.text}</em>}
            </div>
            {onMuse &&
              (onMuse.includes(folderFor(s.name)) ? (
                <button className="button quiet small" title={`Remove from ${label}'s computer`} onClick={() => void copy(s, true)}>
                  Remove from Muse
                </button>
              ) : (
                <button className="button quiet small" title={`Copy to ${label}'s computer`} onClick={() => void copy(s, false)}>
                  Add
                </button>
              ))}
            {s.enabled && (
              <button className="button quiet small" onClick={() => void teach(s)}>
                Send
              </button>
            )}
            <Switch on={s.enabled} onChange={(on) => void toggle(s.name, on)} label={`${s.title} for ${label}`} />
          </article>
        ))}
      </div>
      </section>
      ))}
      {!skills && <p className="empty">Reading the skills folder…</p>}
      {skills?.length === 0 && <p className="empty">No skills. Add a Markdown file to the skills folder.</p>}
    </Page>
  );
}
