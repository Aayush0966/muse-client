// The widget's own controls: a small ⋯ menu that appears on hover or focus,
// holding only what applies (reset, refresh, copy, fullscreen, pin, explain,
// inspect, ask Muse). Nothing here is shown on a widget that has no use for it.
import { button, copyText, h, save } from "./dom";
import type { Widget } from "./widget";

function csv(rows: unknown): string | null {
  if (!Array.isArray(rows) || !rows.length) return null;
  const cell = (v: unknown) => {
    const t = v === null || v === undefined ? "" : typeof v === "object" ? JSON.stringify(v) : String(v);
    return /[",\n]/.test(t) ? `"${t.replace(/"/g, '""')}"` : t;
  };
  if (rows.every((r) => Array.isArray(r))) return (rows as unknown[][]).map((r) => r.map(cell).join(",")).join("\n");
  if (rows.every((r) => r && typeof r === "object" && !Array.isArray(r))) {
    const cols = [...new Set((rows as Record<string, unknown>[]).flatMap((r) => Object.keys(r)))].slice(0, 40);
    return [cols.join(","), ...(rows as Record<string, unknown>[]).map((r) => cols.map((c) => cell(r[c])).join(","))].join("\n");
  }
  return null;
}

export function bar(w: Widget): HTMLElement {
  const head = h("div", "gu-bar");
  if (w.doc.title) head.append(h("span", "gu-title", w.doc.title));
  else head.classList.add("gu-bare");
  const more = button("⋯", "gu-more", undefined, { "aria-label": "Widget options", "aria-haspopup": "menu", "aria-expanded": "false", title: "Widget options" });
  const menu = h("div", "gu-menu", undefined, { role: "menu" });
  menu.hidden = true;
  head.append(more, menu);
  let outside: ((e: Event) => void) | undefined;

  const close = () => {
    menu.hidden = true;
    more.setAttribute("aria-expanded", "false");
    if (outside) document.removeEventListener("pointerdown", outside, true);
    outside = undefined;
  };
  const item = (label: string, run: () => void | Promise<void>) => {
    const b = button(label, "gu-item", (event) => {
      if (!event.isTrusted) return;
      close();
      void run();
    }, { role: "menuitem" });
    menu.append(b);
  };
  const fill = () => {
    menu.replaceChildren();
    const open = !w.body.hidden;
    item(open ? "Collapse" : "Expand", () => {
      w.store.set("gu_collapsed", open);
      w.setShown(!open);
    });
    if (open) item("Fullscreen", () => fullscreen(w));
    if (w.hasRefresh()) item("Refresh", () => w.refresh());
    if (w.hasExport()) {
      item("Copy data", async () => {
        await copyText(JSON.stringify(w.exported(), null, 1));
        w.host.notice?.("Data copied.");
      });
      item("Export", async () => {
        const data = w.exported();
        const first = csv(data.length === 1 ? data[0] : null);
        await (first ? save("muse-widget.csv", first, "text/csv") : save("muse-widget.json", JSON.stringify(data, null, 1)));
      });
    }
    if (w.store.snapshot() && Object.keys(w.store.snapshot()).length) item("Reset", () => w.reset());
    item("Inspect data", () => inspect(w));
    if (w.doc.explain) item("Show explanation", () => explain(w));
    if (w.host.pin && w.host.mode === "chat") item("Pin to workspace", () => pin(w));
    if (w.host.send) item("Ask Muse about this", () => ask(w));
  };
  more.addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    if (!menu.hidden) return close();
    fill();
    menu.hidden = false;
    more.setAttribute("aria-expanded", "true");
    (menu.querySelector("button") as HTMLElement | null)?.focus();
    outside = (e: Event) => {
      if (!head.contains(e.target as Node)) close();
    };
    document.addEventListener("pointerdown", outside, true);
  });
  head.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !menu.hidden) {
      close();
      more.focus();
    }
    if (!menu.hidden && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      const items = [...menu.querySelectorAll<HTMLElement>("button")];
      const at = items.indexOf(document.activeElement as HTMLElement);
      items[(at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]?.focus();
    }
  });
  return head;
}

/** The widget fills the window until closed. It is moved, not copied, so its
    state and timers carry on. */
function fullscreen(w: Widget) {
  const mark = document.createComment("gu");
  const layer = h("div", "gu-full", undefined, { role: "dialog", "aria-modal": "true", "aria-label": "Widget, full screen" });
  const closeButton = button("Close", "gu-close");
  const back = () => {
    document.removeEventListener("keydown", onKey, true);
    mark.replaceWith(w.root);
    layer.remove();
    w.resized();
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      back();
    }
  };
  closeButton.addEventListener("click", back);
  w.root.replaceWith(mark);
  layer.append(closeButton, w.root);
  document.body.append(layer);
  document.addEventListener("keydown", onKey, true);
  closeButton.focus();
  w.resized();
}

function inspect(w: Widget) {
  const panel = w.panel();
  panel.replaceChildren(
    h("p", "gu-panel-title", "What this widget holds"),
    h("pre", "gu-panel-pre", JSON.stringify({ values: w.store.inspect(), problems: w.problems(), nodes: w.doc.nodes, protocol: w.doc.v }, null, 1).slice(0, 8000)),
    h("p", "gu-panel-note", "Kept on this computer. Muse does not see it unless you send it."),
  );
  const row = h("div", "gu-panel-row");
  row.append(button("Close", "", () => w.closePanel()));
  panel.append(row);
  w.openPanel();
}

function explain(w: Widget) {
  const panel = w.panel();
  panel.replaceChildren(h("p", "gu-panel-title", "About this"), h("p", "", w.doc.explain));
  const row = h("div", "gu-panel-row");
  row.append(button("Close", "", () => w.closePanel()));
  panel.append(row);
  w.openPanel();
}

async function pin(w: Widget) {
  const ok = await w.host.pin?.({ title: w.doc.title ?? "Widget", source: w.meta.source, state: w.store.snapshot(), index: w.meta.index });
  w.host.notice?.(ok ? "Pinned to the workspace." : "Could not pin it.");
}

/** Asking Muse about a widget sends nothing until the user has read it. */
function ask(w: Widget) {
  const panel = w.panel();
  const input = h("textarea", "gu-ask", undefined, { rows: 2, placeholder: "Ask Muse about this…", "aria-label": "Your question" });
  const include = h("input", "", undefined, { type: "checkbox", id: `gu-inc-${w.meta.key}` });
  const label = h("label", "gu-check", "Include the current values", { for: include.id });
  const preview = h("pre", "gu-panel-pre");
  preview.hidden = true;
  const values = () => JSON.stringify(w.store.snapshot()).slice(0, 1200);
  const text = () => `${input.value.trim() || "About this widget"}${include.checked ? `\n\nWidget values: ${values()}` : ""}`;
  const refresh = () => {
    preview.hidden = !include.checked;
    preview.textContent = `This will be sent:\n\n${text()}`;
    w.resized();
  };
  include.addEventListener("change", refresh);
  input.addEventListener("input", () => include.checked && refresh());
  const send = button("Send", "gu-primary", async (event) => {
    if (!event.isTrusted || !input.value.trim()) return;
    send.disabled = true;
    const ok = (await w.host.send?.(text(), w.host.message || null)) ?? false;
    w.host.notice?.(ok ? "Sent to Muse." : "Could not send.");
    if (ok) w.closePanel();
    else send.disabled = false;
  });
  const row = h("div", "gu-panel-row");
  row.append(send, button("Cancel", "", () => w.closePanel()));
  const checkRow = h("div", "gu-panel-row");
  checkRow.append(include, label);
  panel.replaceChildren(h("p", "gu-panel-title", "Ask Muse about this widget"), input, checkRow, preview, row);
  w.openPanel();
  input.focus();
}
