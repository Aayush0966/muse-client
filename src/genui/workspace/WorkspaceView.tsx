// Widgets the user pinned from chats. Each is a copy of the block as it was
// pinned, drawn by the same engine; its values are kept here, apart from the
// chat's. It reaches only what the chat gave it: data refs of the chat it came
// from, system readings. It cannot run commands or stop processes from here,
// and it reads live data only while it is on screen.
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { Page } from "../../components/bits";
import type { Account } from "../../types";
import type { Host } from "../core/types";
import { mountBlock, release, widgetFor } from "../index";
import "../styles/workspace.css";

export type Pin = { id: string; title: string; source: string; state: Record<string, unknown> | null; session: string | null; message: string; index: number; at: number };

function hostFor(accountId: string, pin: Pin, openUrl: (url: string) => void): Host {
  return {
    account: accountId,
    session: pin.session,
    message: `pin-${pin.id}`,
    mode: "workspace",
    open: openUrl,
    // Commands, file edits and stopping processes need the chat that showed them.
    canAct: false,
    seed: pin.state && typeof pin.state === "object" ? pin.state : undefined,
  };
}

function Card({
  pin,
  accountId,
  openUrl,
  first,
  last,
  onMove,
  onRename,
  onRemove,
  onOpenChat,
}: {
  pin: Pin;
  accountId: string;
  openUrl: (url: string) => void;
  first: boolean;
  last: boolean;
  onMove: (by: -1 | 1) => void;
  onRename: (title: string) => void;
  onRemove: () => void;
  onOpenChat: () => void;
}) {
  const body = useRef<HTMLDivElement>(null);
  const [wide, setWide] = useState(false);
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(pin.title);
  const [confirm, setConfirm] = useState(false);
  const host = useRef<Host>(hostFor(accountId, pin, openUrl));

  useEffect(() => {
    const where = body.current;
    if (!where) return;
    host.current = hostFor(accountId, pin, openUrl);
    // `force`: a pinned widget is shown even when chats are set to plain text.
    where.replaceChildren(mountBlock(host.current, 0, pin.source, true, true));
    return () => where.replaceChildren();
  }, [accountId, pin.id, pin.source]); // eslint-disable-line react-hooks/exhaustive-deps

  const commit = () => {
    setEditing(false);
    const t = name.trim().slice(0, 120);
    if (t && t !== pin.title) onRename(t);
    else setName(pin.title);
  };

  return (
    <article className={`pin${wide ? " wide" : ""}`}>
      <header className="pin-head">
        {editing ? (
          <input
            className="field bare"
            autoFocus
            value={name}
            maxLength={120}
            aria-label="Widget name"
            onChange={(e) => setName(e.target.value)}
            onBlur={commit}
            onKeyDown={(e) => {
              if (e.key === "Enter") commit();
              if (e.key === "Escape") {
                setName(pin.title);
                setEditing(false);
              }
            }}
          />
        ) : (
          <h3 title="Click to rename" onClick={() => setEditing(true)}>
            {pin.title}
          </h3>
        )}
        <div className="pin-tools">
          <button className="button small" disabled={first} onClick={() => onMove(-1)} aria-label="Move up" title="Move up">
            ↑
          </button>
          <button className="button small" disabled={last} onClick={() => onMove(1)} aria-label="Move down" title="Move down">
            ↓
          </button>
          <button className="button small" onClick={() => widgetFor(host.current, 0)?.refresh()} title="Read live data again">
            Refresh
          </button>
          <button className="button small" onClick={() => widgetFor(host.current, 0)?.reset()} title="Back to how it started">
            Reset
          </button>
          <button className="button small" onClick={() => setWide(!wide)} aria-pressed={wide}>
            {wide ? "Collapse" : "Expand"}
          </button>
          <button className="button small" onClick={onOpenChat} title="Show the chat it came from">
            Open chat
          </button>
          {confirm ? (
            <button className="button small danger" onClick={onRemove} onBlur={() => setConfirm(false)} autoFocus>
              Remove?
            </button>
          ) : (
            <button className="button small" onClick={() => setConfirm(true)}>
              Remove
            </button>
          )}
        </div>
      </header>
      <div ref={body} className="pin-body gu-host" />
    </article>
  );
}

export function WorkspaceView({
  accounts,
  activeId,
  openUrl,
  onOpenChat,
}: {
  accounts: Account[];
  activeId: string;
  openUrl: (url: string) => void;
  onOpenChat: (accountId: string) => void;
}) {
  const [pins, setPins] = useState<Pin[] | null>(null);
  const [error, setError] = useState("");
  const account = accounts.find((a) => a.id === activeId);

  const load = useCallback(() => {
    invoke<Pin[]>("genui_pins", { account: activeId }).then(
      (list) => {
        setPins(list);
        setError("");
      },
      (e) => setError(String(e)),
    );
  }, [activeId]);

  useEffect(() => {
    setPins(null);
    load();
    // Pins made in the chat while this is open.
    const timer = setInterval(() => !document.hidden && load(), 8000);
    return () => {
      clearInterval(timer);
      release(activeId);
    };
  }, [activeId, load]);

  const rename = (pin: Pin, title: string) => {
    setPins((all) => all?.map((p) => (p.id === pin.id ? { ...p, title } : p)) ?? null);
    invoke("genui_pin_edit", { account: activeId, pin: pin.id, title }).catch((e) => setError(String(e)));
  };
  const remove = (pin: Pin) => {
    setPins((all) => all?.filter((p) => p.id !== pin.id) ?? null);
    invoke("genui_pin_remove", { account: activeId, pin: pin.id }).catch((e) => setError(String(e)));
  };
  const move = (pin: Pin, by: -1 | 1) => {
    if (!pins) return;
    const at = pins.findIndex((p) => p.id === pin.id);
    const to = at + by;
    if (at < 0 || to < 0 || to >= pins.length) return;
    const next = pins.slice();
    [next[at], next[to]] = [next[to], next[at]];
    setPins(next);
    invoke("genui_pin_order", { account: activeId, order: next.map((p) => p.id) }).catch((e) => setError(String(e)));
  };
  const open = (pin: Pin) => {
    invoke("genui_open_chat", { account: activeId, session: pin.session })
      .then(() => onOpenChat(activeId))
      .catch((e) => setError(String(e)));
  };

  return (
    <Page
      title="Workspace"
      intro={`Widgets you pinned from ${account?.label ?? "this account"}'s chats. They keep their own values. Live ones refresh only while you can see them. Pin one from the ⋯ menu on any widget in a chat.`}
      actions={
        <button className="button small" onClick={load}>
          Reload
        </button>
      }
    >
      {error && <p className="pin-note bad">{error}</p>}
      {pins === null && !error && <p className="pin-note">Loading…</p>}
      {pins?.length === 0 && <p className="pin-note">Nothing pinned yet. Open a chat, find a chart, calculator or monitor you want to keep, and choose “Pin to workspace” from its ⋯ menu.</p>}
      <div className="pins">
        {pins?.map((pin, i) => (
          <Card
            key={pin.id}
            pin={pin}
            accountId={activeId}
            openUrl={openUrl}
            first={i === 0}
            last={i === pins.length - 1}
            onMove={(by) => move(pin, by)}
            onRename={(t) => rename(pin, t)}
            onRemove={() => remove(pin)}
            onOpenChat={() => open(pin)}
          />
        ))}
      </div>
    </Page>
  );
}
