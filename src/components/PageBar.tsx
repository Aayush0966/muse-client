import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type CSSProperties, type PointerEvent } from "react";
import { BESIDE_PX, DEFAULT_SPLIT, GUTTER_PX, loadSplit, saveSplit, shortUrl, TOOLBAR_HEIGHT_PX } from "../storage";
import type { Account, TabStatus } from "../types";
import { actionOf, locationOf, tabLabel } from "../chat/browserActivity";
import { Favicon, TabActivity } from "./bits";
import { Icon } from "./icons";

/** Whether the page has room beside the chat, as Rust lays it out. */
function useBeside() {
  const [beside, setBeside] = useState(() => window.innerWidth >= BESIDE_PX);
  useEffect(() => {
    const follow = () => setBeside(window.innerWidth >= BESIDE_PX);
    window.addEventListener("resize", follow);
    return () => window.removeEventListener("resize", follow);
  }, []);
  return beside;
}

/** The page open beside the chat: the edge between them, and its bar. */
export function PageBar(props: Parameters<typeof Toolbar>[0]) {
  const beside = useBeside();
  const [split, setSplit] = useState(loadSplit);
  const dragging = useRef(false);
  const mounted = useRef(false);
  const queued = useRef(0);
  // The native panes follow the interface, one step per frame.
  useEffect(() => {
    if (!mounted.current) {
      mounted.current = true;
      if (split === DEFAULT_SPLIT) return;
    }
    cancelAnimationFrame(queued.current);
    queued.current = requestAnimationFrame(() => {
      queued.current = 0;
      void invoke("set_split", { chat: split }).catch(console.error);
    });
    return () => {
      cancelAnimationFrame(queued.current);
      queued.current = 0;
    };
  }, [split]);
  const move = (e: PointerEvent) => {
    if (dragging.current) setSplit(Math.min(0.72, Math.max(0.28, (e.clientX - GUTTER_PX / 2) / window.innerWidth)));
  };
  const drop = () => {
    dragging.current = false;
    saveSplit(split);
  };
  return (
    <div className="beside">
      {beside && (
        <div
          className="beside-edge"
          style={{ left: `${split * 100}%`, width: GUTTER_PX }}
          title="Drag to resize. Double-click to reset."
          onPointerDown={(e) => {
            dragging.current = true;
            e.currentTarget.setPointerCapture(e.pointerId);
          }}
          onPointerMove={move}
          onPointerUp={drop}
          onPointerCancel={drop}
          onDoubleClick={() => {
            saveSplit(0);
            setSplit(loadSplit());
          }}
        />
      )}
      <div className="toolbars" style={{ height: TOOLBAR_HEIGHT_PX, marginLeft: beside ? `calc(${split * 100}% + ${GUTTER_PX}px)` : 0 }}>
        <Toolbar {...props} />
      </div>
    </div>
  );
}

/** The bar over a page: the Muse's other pages, where it is, who is driving. */
function Toolbar({
  accounts,
  pages,
  tab,
  hue,
  onShow,
}: {
  accounts: Account[];
  pages: TabStatus[];
  tab: TabStatus;
  hue: string;
  onShow: (tabId: string, accountId: string) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const tabId = tab.tab_id;
  useEffect(() => {
    setDraft(null);
  }, [tabId]);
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
      {pages.length > 1 && (
        <div className="page-tabs" role="tablist" aria-label="Pages">
          {pages.map((p) => {
            const name = tabLabel(p) + " · " + (p.title || locationOf(p));
            const action = actionOf(p);
            return (
              <button
                key={p.tab_id}
                role="tab"
                className={p.asleep ? "asleep" : undefined}
                aria-selected={p.tab_id === tabId}
                aria-label={name}
                title={[name, p.asleep ? "Sleeping — click to wake" : action].filter(Boolean).join(" · ")}
                onClick={() => onShow(p.tab_id, p.account_id)}
              >
                <Favicon url={p.url} />
                {p.working && <span className="acting-page">{name}</span>}
                {p.working ? <span className="live-dot" /> : p.attention && <span className="dot wait" />}
              </button>
            );
          })}
        </div>
      )}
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
      <TabActivity muses={tab.muses.map(m => ({
        ...m, action: m.action ? actionOf(tab) : null,
      }))} accounts={accounts} compact />
      {/* Nothing to take over in a page Muse never touched. */}
      {(tab.takeover || tab.muses.length > 0) && (
        <button
          className={`button drive${tab.takeover ? " warn" : tab.working ? " live" : ""}`}
          onClick={() => void invoke(tab.takeover ? "release_tab" : "take_over_tab", { tabId }).catch(console.error)}
          title={tab.takeover ? "Hand this tab back to Muse" : "Stop Muse acting in this tab"}
        >
          <Icon name="hand" size={14} />
          <span className="label">{tab.takeover ? "Hand back" : "Take over"}</span>
        </button>
      )}
      <button className="icon-button" onClick={() => void invoke("close_tab", { tabId }).catch(console.error)} title="Close this page (Ctrl+W)" aria-label="Close this page">
        <Icon name="close" />
      </button>
      <button className="icon-button" onClick={() => onShow(tab.account_id, tab.account_id)} title="Hide pages, back to the chat" aria-label="Hide pages">
        <Icon name="collapse" />
      </button>
    </div>
  );
}
