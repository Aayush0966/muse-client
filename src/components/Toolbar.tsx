import { invoke } from "@tauri-apps/api/core";
import { useState, type CSSProperties } from "react";
import { shortUrl } from "../storage";
import type { Account, TabStatus } from "../types";
import { TabActivity } from "./bits";
import { Icon } from "./icons";

/** The bar over a page tab: where it is, and who is driving. */
export function Toolbar({
  accounts,
  tab,
  hue,
}: {
  accounts: Account[];
  tab: TabStatus;
  hue: string;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const tabId = tab.tab_id;
  const act = (command: string) => void invoke(command, { id: tabId }).catch(console.error);

  async function go() {
    const url = draft?.trim();
    if (!url) return;
    try {
      await invoke("browser_navigate", { id: tabId, url });
      setDraft(null);
      (document.activeElement as HTMLElement | null)?.blur();
    } catch (e) {
      console.error("navigate failed", e);
    }
  }

  return (
    <div className="toolbar" style={{ "--hue": hue } as CSSProperties}>
      <div className={`thread${tab.working ? " busy" : ""}`} />
      <div className="toolbar-nav">
        <button className="icon-button" onClick={() => act("browser_back")} aria-label="Back" title="Back">
          <Icon name="back" />
        </button>
        <button className="icon-button" onClick={() => act("browser_forward")} aria-label="Forward" title="Forward">
          <Icon name="forward" />
        </button>
        <button className="icon-button" onClick={() => act("browser_reload")} aria-label="Reload" title="Reload">
          <Icon name="reload" size={14} />
        </button>
      </div>
      <input
        className="address"
        aria-label="Address"
        spellCheck={false}
        value={draft ?? shortUrl(tab.url)}
        placeholder="Type an address"
        onFocus={(e) => {
          setDraft(tab.url);
          const input = e.currentTarget;
          requestAnimationFrame(() => input.select());
        }}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => setDraft(null)}
        onKeyDown={(e) => {
          if (e.key === "Enter") void go();
          else if (e.key === "Escape") e.currentTarget.blur();
        }}
      />
      <TabActivity muses={tab.muses} accounts={accounts} compact />
      <button
        className={`button drive${tab.takeover ? " warn" : tab.working ? " live" : ""}`}
        onClick={() => void invoke(tab.takeover ? "release_tab" : "take_over_tab", { tabId }).catch(console.error)}
        title={tab.takeover ? "Hand this tab back to Muse" : "Stop Muse acting in this tab"}
      >
        <Icon name="hand" size={14} />
        <span className="label">{tab.takeover ? "Hand back" : "Take over"}</span>
      </button>
    </div>
  );
}
