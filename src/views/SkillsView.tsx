import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { Page, Segmented, Switch } from "../components/bits";
import { useCommand } from "../hooks";
import type { Account, Skill } from "../types";

export function SkillsView({ accounts, activeId }: { accounts: Account[]; activeId: string }) {
  const [who, setWho] = useState(activeId);
  const accountId = accounts.some((a) => a.id === who) ? who : activeId;
  const [skills, refresh] = useCommand<Skill[]>("get_skills", { accountId });
  const [status, setStatus] = useState<{ name: string; text: string } | null>(null);
  const label = accounts.find((a) => a.id === accountId)?.label ?? "Muse";

  async function toggle(name: string, enabled: boolean) {
    await invoke("set_skill_enabled", { accountId, name, enabled }).catch(console.error);
    await invoke("set_account_skills", { id: accountId }).catch(console.error);
    await refresh();
  }

  async function teach(skill: Skill) {
    setStatus({ name: skill.name, text: "Sending…" });
    try {
      await invoke("send_to_chat", {
        accountId,
        text: `Please follow this from now on.\n\n${skill.content}`,
        submit: true,
      });
      setStatus({ name: skill.name, text: "Sent" });
    } catch (e) {
      setStatus({ name: skill.name, text: String(e) });
    }
  }

  return (
    <Page
      title="Skills"
      intro="Short instructions a Muse can pick up. Switched-on skills are offered to that Muse automatically through the bridge; Send puts one straight into its chat."
      actions={
        <button className="button quiet" onClick={() => void invoke("open_agent_folder", { kind: "skills" })}>
          Open folder
        </button>
      }
    >
      <Segmented label="Which Muse" value={accountId} onChange={setWho} options={accounts.map((a) => ({ value: a.id, label: a.label }))} />
      <div className="list">
        {skills?.map((s) => (
          <article key={s.name} className="item">
            <div className="item-text">
              <strong>{s.title}</strong>
              <span>{s.description}</span>
              {status?.name === s.name && <em>{status.text}</em>}
            </div>
            {s.enabled && (
              <button className="button quiet small" onClick={() => void teach(s)}>
                Send
              </button>
            )}
            <Switch on={s.enabled} onChange={(on) => void toggle(s.name, on)} label={`${s.title} for ${label}`} />
          </article>
        ))}
      </div>
      {skills?.length === 0 && <p className="empty">No skills. Add a Markdown file to the skills folder.</p>}
    </Page>
  );
}
