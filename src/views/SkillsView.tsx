import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Mark } from "../components/bits";
import { useCommand } from "../hooks";
import { hueFor } from "../storage";
import type { Account, LightStatus, Skill } from "../types";

// Must match `skill_folder` in src-tauri/src/agents.rs.
const folderFor = (name: string) => `muse-client-${name.toLowerCase().replace(/[^a-z0-9]/g, "-")}`;

/** Repositories whose skills change how a Muse talks or works. */
const STYLE_SOURCES = ["JuliusBrussee/caveman", "DietrichGebert/ponytail", "blader/humanizer", "mattpocock/skills"];

/** The skill folders on one Muse's computer: still reading, or why not. */
type Shelf = { folders: string[] | null; problem: string | null };

function useShelves(accounts: Account[]) {
  const [shelves, setShelves] = useState<Record<string, Shelf>>({});
  const ids = accounts.map((a) => a.id).join(",");
  const set = (id: string, shelf: Shelf) => setShelves((all) => ({ ...all, [id]: shelf }));
  useEffect(() => {
    let stale = false;
    for (const id of ids.split(",")) {
      void (async () => {
        const [status] = await invoke<LightStatus[]>("light_status", { accounts: [id] });
        if (!status?.signed_in) return !stale && set(id, { folders: null, problem: "Not signed in" });
        const folders = await invoke<string[]>("muse_skills", { account: id });
        if (!stale) set(id, { folders, problem: null });
      })().catch((e) => !stale && set(id, { folders: null, problem: String(e) }));
    }
    return () => {
      stale = true;
    };
  }, [ids]);
  /** Record a change without asking the Muse computer again. */
  const note = (id: string, folder: string, added: boolean) =>
    setShelves((all) => {
      const folders = all[id]?.folders ?? [];
      const next = added ? [...new Set([...folders, folder])] : folders.filter((f) => f !== folder);
      return { ...all, [id]: { folders: next, problem: null } };
    });
  return [shelves, note] as const;
}

/** A section of Settings: which skills each Muse has. */
export function SkillsView({
  accounts,
  activeId,
  museNameOf,
}: {
  accounts: Account[];
  activeId: string;
  museNameOf: (id: string) => string | null | undefined;
}) {
  const [skills] = useCommand<Skill[]>("get_skills", { accountId: activeId });
  const [shelves, note] = useShelves(accounts);
  /** "account/skill" pairs being added or removed. */
  const [busy, setBusy] = useState<string[]>([]);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [adding, setAdding] = useState("");
  const [filter, setFilter] = useState("");

  const nameOf = (a: Account) => museNameOf(a.id) || a.label;
  const has = (id: string, skill: Skill) => shelves[id]?.folders?.includes(folderFor(skill.name)) ?? false;
  const reachable = accounts.filter((a) => shelves[a.id]?.folders);

  async function change(account: Account, skill: Skill, add: boolean) {
    const key = `${account.id}/${skill.name}`;
    setBusy((all) => [...all, key]);
    setErrors(({ [skill.name]: _, ...rest }) => rest);
    try {
      await invoke(add ? "muse_skill_add" : "muse_skill_remove", { account: account.id, name: skill.name });
      note(account.id, folderFor(skill.name), add);
      await invoke("set_account_skills", { id: account.id }).catch(console.error);
      return true;
    } catch (e) {
      setErrors((all) => ({ ...all, [skill.name]: `${nameOf(account)}: ${e}` }));
      return false;
    } finally {
      setBusy((all) => all.filter((k) => k !== key));
    }
  }

  const missing = (skills ?? []).flatMap((s) => reachable.filter((a) => !has(a.id, s)).map((a) => [a, s] as const));

  async function addAll() {
    for (const [i, [account, skill]] of missing.entries()) {
      setAdding(`Adding ${i + 1} of ${missing.length}…`);
      if (!(await change(account, skill, true))) break;
    }
    setAdding("");
  }

  const wanted = filter.trim().toLowerCase();
  const found = (skills ?? []).filter((s) => !wanted || `${s.title} ${s.description}`.toLowerCase().includes(wanted));
  const styles = (s: Skill) => !!s.source && STYLE_SOURCES.includes(s.source);
  const groups = [
    { title: "Ways of working", skills: found.filter(styles) },
    { title: "Everyday", skills: found.filter((s) => !s.source) },
    { title: "How-to, from GitHub", skills: found.filter((s) => s.source && !styles(s)) },
  ].filter((g) => g.skills.length > 0);

  const where = (skill: Skill) => {
    const on = accounts.filter((a) => has(a.id, skill));
    if (!reachable.length) return "";
    if (!on.length) return "Not added";
    if (on.length > 1 && on.length === accounts.length) return accounts.length === 2 ? "Added to both" : "Added to all";
    return `Added to ${on.map(nameOf).join(", ")}`;
  };

  return (
    <>
      <div className="section-head">
        <p>A Muse uses an added skill on its own when it fits. To ask for one, type / in the chat. Tap a picture to add or remove it.</p>
        <div className="page-actions">
          <input className="field filter" value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Find a skill" aria-label="Find a skill" />
          {(missing.length > 0 || adding) && (
            <button className="button" disabled={!!adding} onClick={() => void addAll()}>
              {adding || "Add all"}
            </button>
          )}
          <button className="button quiet" onClick={() => void invoke("open_agent_folder")}>
            Open folder
          </button>
        </div>
      </div>
      {accounts.map(
        (a) =>
          shelves[a.id]?.problem && (
            <p key={a.id} className="error">
              Can't see {nameOf(a)}'s skills: {shelves[a.id].problem}
            </p>
          ),
      )}
      {groups.map((group) => (
        <section key={group.title} className="group">
          <h2>{group.title}</h2>
          <div className="list">
            {group.skills.map((s) => (
              <article key={s.name} className="item">
                <div className="item-text">
                  <strong>{s.title}</strong>
                  <span>{s.description}</span>
                  <em>{[where(s), s.source && `github.com/${s.source}`].filter(Boolean).join(" · ")}</em>
                  {errors[s.name] && <em className="error">{errors[s.name]}</em>}
                </div>
                <div className="on-muses">
                  {accounts.map((a) => {
                    const on = has(a.id, s);
                    const waiting = busy.includes(`${a.id}/${s.name}`) || !shelves[a.id];
                    const label = shelves[a.id]?.problem
                      ? `${nameOf(a)}: ${shelves[a.id].problem}`
                      : on
                        ? `On ${nameOf(a)}. Remove`
                        : `Add to ${nameOf(a)}`;
                    return (
                      <button
                        key={a.id}
                        className={`on-muse${on ? " on" : ""}${waiting ? " waiting" : ""}`}
                        disabled={waiting || !shelves[a.id]?.folders}
                        aria-pressed={on}
                        aria-label={label}
                        title={label}
                        onClick={() => void change(a, s, !on)}
                      >
                        <Mark name={nameOf(a)} hue={hueFor(accounts, a.id)} size={30} account={a.id} />
                        <span className="on-sign" aria-hidden="true">
                          {on ? "✓" : "+"}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </article>
            ))}
          </div>
        </section>
      ))}
      {!skills && <p className="empty">Reading the skills folder…</p>}
      {skills?.length === 0 && <p className="empty">No skills. Add a Markdown file to the skills folder.</p>}
      {!!skills?.length && !found.length && <p className="empty">No skill matches “{filter}”.</p>}
    </>
  );
}
