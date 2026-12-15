import { invoke } from "@tauri-apps/api/core";
import { useState, type CSSProperties } from "react";
import { shortUrl } from "../storage";
import type { Account, TabStatus } from "../types";
import { Mark, TabActivity } from "./bits";
import { Icon } from "./icons";

/** The bar over one pane: where it is, and who is driving. */
export function Toolbar({
  accountId,
  accounts,
  tab,
  hue,
  museName,
  shortName,
  onAsk,
}: {
  accountId: string;
  accounts: Account[];
  tab: TabStatus | undefined;
  hue: string;
  museName: string;
  shortName: string;
  onAsk: () => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const page = tab?.kind === "page";
  const tabId = tab?.tab_id ?? accountId;
  const act = (command: string) => void invoke(command, { id: tabId }).catch(console.error);

  async function go() {
    const url = draft?.trim();
    if (!url) return;
    try {
      // From the chat, a site opens in a new tab so the chat stays put.
      if (page) await invoke("browser_navigate", { id: tabId, url });
      else await invoke("open_tab", { accountId, url, show: true });
      setDraft(null);
      (document.activeElement as HTMLElement | null)?.blur();
    } catch (e) {
      console.error("navigate failed", e);
    }
  }

  const shown = page ? shortUrl(tab.url) : `Chat with ${museName}`;
  return (
    <div className="toolbar" style={{ "--hue": hue } as CSSProperties}>
      <div className={`thread${tab?.working ? " busy" : ""}`} />
      <div className="toolbar-nav">
        <button className="icon-button" disabled={!page} onClick={() => act("browser_back")} aria-label="Back" title="Back">
          <Icon name="back" />
        </button>
        <button className="icon-button" disabled={!page} onClick={() => act("browser_forward")} aria-label="Forward" title="Forward">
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
        value={draft ?? shown}
        placeholder="Type an address"
        onFocus={(e) => {
          setDraft(page ? tab.url : "");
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
      {page && <TabActivity muses={tab.muses} accounts={accounts} compact />}
      <button
        className={`button drive${tab?.takeover ? " warn" : tab?.working && page ? " live" : ""}`}
        disabled={!tab}
        onClick={() => void invoke(tab?.takeover ? "release_tab" : "take_over_tab", { tabId }).catch(console.error)}
        title={tab?.takeover ? "Hand this tab back to Muse" : "Stop Muse acting in this tab"}
      >
        <Icon name="hand" size={14} />
        <span className="label">{tab?.takeover ? "Hand back" : "Take over"}</span>
      </button>
      <button className="button ask" onClick={onAsk} title="Ask a Muse for help with this tab" aria-label={`Ask ${shortName}`}>
        <Mark name={shortName} hue={hue} account={accountId} />
        <span className="label">Ask {shortName}</span>
      </button>
    </div>
  );
}
