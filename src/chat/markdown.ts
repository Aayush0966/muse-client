// Markdown to DOM nodes. The text comes from Muse, which reads untrusted web
// pages, so nothing is ever parsed as HTML: marked only splits it into
// tokens and every piece of text is set as text. Remote images are links, so
// showing a message never contacts a server. Code is highlighted with
// highlight.js, which escapes what it colours, so highlighted code is text
// too — never innerHTML from Muse.
import { invoke } from "@tauri-apps/api/core";
import hljs from "highlight.js/lib/common";
import { marked, type Token, type Tokens } from "marked";

export type Open = (url: string) => void;

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className = "",
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

const NAMED: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " " };

function decode(text: string): string {
  return text.replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (whole, name: string) => {
    if (name[0] !== "#") return NAMED[name.toLowerCase()] ?? whole;
    const code = name[1].toLowerCase() === "x" ? parseInt(name.slice(2), 16) : Number(name.slice(1));
    return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : whole;
  });
}

/** How long a press must last to copy instead of open. */
const LONG_PRESS_MS = 550;

/** Allow only safe external schemes in DOM `href` attributes; never `javascript:`/`data:`/`sandbox:`. */
function safeLinkHref(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "#";
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === "http:" || parsed.protocol === "https:" || parsed.protocol === "mailto:") {
      return parsed.href;
    }
  } catch {
    // Non-URL or invalid scheme stays "#".
  }
  return "#";
}

function copyIconSvg(): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const rect = document.createElementNS(ns, "rect");
  rect.setAttribute("x", "9");
  rect.setAttribute("y", "9");
  rect.setAttribute("width", "11");
  rect.setAttribute("height", "11");
  rect.setAttribute("rx", "2");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", "M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1");
  svg.append(rect, path);
  return svg;
}

/** A link: click opens; right-click, long press, or the inline copy icon copies
    the real URL. `data-href` lets the message list every URL in plain text, so
    link text can never hide where it goes. */
function link(href: string, open: Open): { wrap: HTMLSpanElement; a: HTMLAnchorElement } {
  const wrap = el("span", "link");
  const a = el("a");
  a.href = safeLinkHref(href);
  a.title = `${href}\nClick to open · Right-click or hold to copy`;
  a.dataset.href = href;
  const copy = el("button", "link-copy");
  copy.type = "button";
  copy.title = "Copy link";
  copy.setAttribute("aria-label", `Copy link ${href}`);
  const resetCopy = () => {
    copy.replaceChildren(copyIconSvg());
    wrap.classList.remove("copied", "copy-failed");
  };
  resetCopy();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const copied = () =>
    void copyText(href).then((ok) => {
      copy.textContent = ok ? "Copied" : "Copy failed";
      wrap.classList.toggle("copied", ok);
      wrap.classList.toggle("copy-failed", !ok);
      clearTimeout(timer);
      timer = setTimeout(resetCopy, 1500);
    });
  copy.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    copied();
  });
  let press: ReturnType<typeof setTimeout> | undefined;
  let held = false;
  a.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    held = false;
    press = setTimeout(() => {
      held = true;
      copied();
    }, LONG_PRESS_MS);
  });
  for (const end of ["pointerup", "pointerleave", "pointercancel"]) a.addEventListener(end, () => clearTimeout(press));
  a.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    copied();
  });
  a.addEventListener("click", (event) => {
    event.preventDefault();
    // The press already copied; do not also open.
    if (held) return void (held = false);
    // A script (or a page) must not open files in the computer's programs.
    if (href.startsWith("sandbox://") && !event.isTrusted) return;
    open(href);
  });
  a.addEventListener("auxclick", (event) => {
    if (event.button !== 1) return;
    event.preventDefault();
    if (href.startsWith("sandbox://") && !event.isTrusted) return;
    open(href);
  });
  wrap.append(a, copy);
  return { wrap, a };
}

/** Every URL linked in `node`, once each, in order. */
export function linksIn(node: ParentNode): string[] {
  return [...new Set([...node.querySelectorAll<HTMLAnchorElement>("a[data-href]")].map((a) => a.dataset.href!))];
}

/** Copy `text` via Rust's native Wayland/GTK clipboard command first (so
    WebKitGTK on Wayland never drops clipboard ownership), falling back to the
    browser Clipboard API and legacy `execCommand("copy")` on other platforms. */
export async function copyText(text: string): Promise<boolean> {
  try {
    await invoke("copy_text", { text });
    return true;
  } catch {
    // Non-Linux or outside Tauri: fall back to browser clipboard APIs.
  }
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    // Last resort: select a temporary textarea and use the legacy command.
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch {
      ok = false;
    }
    area.remove();
    return ok;
  }
}

/** A button that puts `text` on the clipboard and says how it went. */
export function copyButton(text: string, label = "Copy"): HTMLButtonElement {
  const copy = el("button", "", label);
  copy.type = "button";
  copy.title = "Copy";
  let timer: ReturnType<typeof setTimeout> | undefined;
  copy.addEventListener("click", () => {
    void copyText(text).then((ok) => {
      copy.textContent = ok ? "Copied" : "Copy failed";
      clearTimeout(timer);
      timer = setTimeout(() => {
        copy.textContent = label;
      }, 1500);
    });
  });
  return copy;
}

const HIGHLIGHT_CACHE_MAX = 80;
const highlightCache = new Map<string, { value: string; language: string } | null>();

/** Highlighted code and the language used, or null when none fits. A block
    with no language is guessed, when it is short enough to guess quickly and
    not actively streaming (avoiding 35-grammar auto-detect on every frame). */
export function highlight(code: string, language: string, streaming = false): { node: HTMLElement; language: string } | null {
  try {
    if (streaming) return null;
    const cacheKey = `${language}\0${code}`;
    let cached = highlightCache.get(cacheKey);
    if (cached !== undefined) {
      // Refresh LRU position.
      highlightCache.delete(cacheKey);
      highlightCache.set(cacheKey, cached);
    } else {
      let result: { value: string; language?: string } | null = null;
      if (language && hljs.getLanguage(language)) result = hljs.highlight(code, { language });
      else if (!language && code.length < 20_000) {
        const guess = hljs.highlightAuto(code);
        if (guess.language && guess.relevance >= 5) result = guess;
      }
      cached = result ? { value: result.value, language: language || result.language || "" } : null;
      highlightCache.set(cacheKey, cached);
      if (highlightCache.size > HIGHLIGHT_CACHE_MAX) {
        highlightCache.delete(highlightCache.keys().next().value!);
      }
    }
    if (!cached) return null;
    const node = el("code");
    node.append(document.createRange().createContextualFragment(cached.value));
    return { node, language: cached.language };
  } catch {
    return null;
  }
}

/** What runs a code block, set by the chat (run.ts). */
type Runner = { can: (language: string) => boolean; run: (code: string, language: string) => HTMLElement };
let runner: Runner | null = null;
export function setRunner(next: Runner) {
  runner = next;
}

/** Long blocks fold so a wall of code never swallows the reply. */
const FOLD_AFTER = 18;

function codeBlock(code: string, language: string, streaming = false): HTMLElement {
  const wrap = el("div", "code");
  const head = el("div", "code-head");
  const lines = code.replace(/\n$/, "").split("\n").length;
  const actions = el("span", "code-actions");
  if (lines > FOLD_AFTER) {
    wrap.classList.add("folded");
    const toggle = el("button", "", `Show all ${lines} lines`);
    toggle.type = "button";
    toggle.setAttribute("aria-expanded", "false");
    toggle.addEventListener("click", () => {
      const folded = wrap.classList.toggle("folded");
      toggle.textContent = folded ? `Show all ${lines} lines` : "Show less";
      toggle.setAttribute("aria-expanded", String(!folded));
    });
    actions.append(toggle);
  }
  const wrapToggle = el("button", "", "Wrap");
  wrapToggle.type = "button";
  wrapToggle.title = "Wrap long lines instead of scrolling sideways";
  wrapToggle.setAttribute("aria-pressed", "false");
  wrapToggle.addEventListener("click", () => {
    const wrapped = wrap.classList.toggle("wrap");
    wrapToggle.textContent = wrapped ? "Unwrap" : "Wrap";
    wrapToggle.setAttribute("aria-pressed", String(wrapped));
  });
  actions.append(wrapToggle, copyButton(code));
  const lit = highlight(code, language, streaming);
  const shown = language || lit?.language || "";
  head.append(el("span", "", `${shown || "Code"} · ${lines} ${lines === 1 ? "line" : "lines"}`), actions);
  const pre = el("pre");
  pre.append(lit?.node ?? el("code", "", code));
  wrap.append(head, pre);
  if (runner?.can(shown)) {
    // Only the user's own click runs it, never something the page did.
    const go = el("button", "run", "Run");
    go.type = "button";
    go.title = "Run this code in an isolated sandbox";
    go.addEventListener("click", (event) => {
      if (!event.isTrusted || !runner) return;
      wrap.querySelector(":scope > .run-result")?.remove();
      const result = el("div", "run-result");
      const close = el("button", "", "Clear");
      close.type = "button";
      close.addEventListener("click", () => {
        result.remove();
        go.textContent = "Run";
      });
      result.append(runner.run(code, shown), close);
      wrap.append(result);
      go.textContent = "Run again";
    });
    actions.prepend(go);
  }
  return wrap;
}

type CalloutKind = "note" | "tip" | "important" | "warning" | "caution" | "result" | "key";

/** GitHub-style `> [!NOTE]` markers, and paragraphs that lead with a
    keyword ("Important:", "TL;DR", "Result:") — what matters stands out
    instead of reading like the rest of the reply. */
const GH_CALLOUT: Record<string, { kind: CalloutKind; title: string }> = {
  NOTE: { kind: "note", title: "Note" },
  TIP: { kind: "tip", title: "Tip" },
  IMPORTANT: { kind: "important", title: "Important" },
  WARNING: { kind: "warning", title: "Warning" },
  CAUTION: { kind: "caution", title: "Caution" },
};

const LEAD_CALLOUT: Record<string, { kind: CalloutKind; title: string }> = {
  note: { kind: "note", title: "Note" },
  tip: { kind: "tip", title: "Tip" },
  important: { kind: "important", title: "Important" },
  warning: { kind: "warning", title: "Warning" },
  result: { kind: "result", title: "Result" },
  "key takeaway": { kind: "key", title: "Key takeaway" },
  "tl;dr": { kind: "key", title: "TL;DR" },
};

function calloutBox(kind: CalloutKind, title: string): HTMLElement {
  const box = el("div", `callout callout-${kind}`);
  box.append(el("div", "callout-head", title));
  return box;
}

/** A paragraph whose first word is a strong keyword becomes a callout.
    Returns the box contents (tokens after the keyword) or null. */
function leadCallout(token: Tokens.Paragraph): { kind: CalloutKind; title: string; rest: Token[] } | null {
  const tokens = token.tokens ?? [];
  const first = tokens[0];
  if (first?.type !== "strong") return null;
  const word = (first as Tokens.Strong).text.replace(/:$/, "").toLowerCase();
  const found = LEAD_CALLOUT[word];
  if (!found) return null;
  const rest = tokens.slice(1);
  const next = rest[0];
  if (next?.type === "text") rest[0] = { ...next, text: next.text.replace(/^:\s*/, "") };
  return { ...found, rest };
}

/** A `> [!NOTE]` blockquote becomes a callout, marker stripped. */
function ghCallout(token: Tokens.Blockquote): { kind: CalloutKind; title: string; rest: Token[] } | null {
  const first = token.tokens?.[0];
  if (first?.type !== "paragraph") return null;
  const inline = (first as Tokens.Paragraph).tokens ?? [];
  const head = inline[0];
  if (head?.type !== "text") return null;
  const match = /^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]\s*/i.exec(head.text);
  if (!match) return null;
  const found = GH_CALLOUT[match[1].toUpperCase()];
  const stripped = {
    ...first,
    tokens: [{ ...head, text: head.text.slice(match[0].length) }, ...inline.slice(1)],
  };
  return { ...found, rest: [stripped, ...(token.tokens ?? []).slice(1)] };
}

export type MediaHook = (src: string, alt: string, title?: string) => HTMLElement | null;
export type CheckHook = (items: { label: string; checked: boolean }[]) => void;
export type MarkdownOptions = {
  media?: MediaHook;
  onCheckSubmit?: CheckHook;
  streaming?: boolean;
};

function build(tokens: Token[], parent: Node, open: Open, opts?: MarkdownOptions) {
  const nest = (tag: keyof HTMLElementTagNameMap, children: Token[] | undefined, into = parent) => {
    const node = el(tag);
    build(children ?? [], node, open, opts);
    into.appendChild(node);
    return node;
  };
  for (const token of tokens) {
    switch (token.type) {
      case "paragraph": {
        const callout = leadCallout(token as Tokens.Paragraph);
        if (!callout) {
          nest("p", token.tokens);
          break;
        }
        const box = calloutBox(callout.kind, callout.title);
        const body = el("p");
        build(callout.rest, body, open, opts);
        box.append(body);
        parent.appendChild(box);
        break;
      }
      case "heading":
        nest((token as Tokens.Heading).depth < 3 ? "h2" : "h3", token.tokens);
        break;
      case "text":
        if ("tokens" in token && token.tokens) build(token.tokens, parent, open, opts);
        else parent.appendChild(document.createTextNode(decode(token.text)));
        break;
      case "escape":
        parent.appendChild(document.createTextNode(token.text));
        break;
      case "strong":
        nest("strong", token.tokens);
        break;
      case "em":
        nest("em", token.tokens);
        break;
      case "del":
        nest("del", token.tokens);
        break;
      case "codespan":
        parent.appendChild(el("code", "", token.text));
        break;
      case "code":
        parent.appendChild(
          codeBlock(token.text, ((token as Tokens.Code).lang ?? "").split(/\s/)[0], Boolean(opts?.streaming && !fenceClosed(token.raw))),
        );
        break;
      case "br":
        parent.appendChild(el("br"));
        break;
      case "hr":
        parent.appendChild(el("hr"));
        break;
      case "blockquote": {
        const callout = ghCallout(token as Tokens.Blockquote);
        if (!callout) {
          nest("blockquote", token.tokens);
          break;
        }
        const box = calloutBox(callout.kind, callout.title);
        build(callout.rest, box, open, opts);
        parent.appendChild(box);
        break;
      }
      case "link": {
        const { wrap, a } = link(token.href, open);
        build(token.tokens ?? [], a, open, opts);
        parent.appendChild(wrap);
        break;
      }
      case "image": {
        const imgToken = token as Tokens.Image;
        if (opts?.media) {
          const mediaNode = opts.media(imgToken.href, imgToken.text || "", imgToken.title || undefined);
          if (mediaNode) {
            parent.appendChild(mediaNode);
            break;
          }
        }
        if (imgToken.href.startsWith("sandbox://")) break;
        const { wrap, a } = link(imgToken.href, open);
        a.textContent = `Image: ${imgToken.text || imgToken.href}`;
        parent.appendChild(wrap);
        break;
      }
      case "list": {
        const listToken = token as Tokens.List;
        const hasTasks = !!opts?.onCheckSubmit && listToken.items.some((it) => it.task);
        const list = el(listToken.ordered ? "ol" : "ul", hasTasks ? "md-task-list" : "");
        const start = listToken.start;
        if (typeof start === "number" && start !== 1) list.setAttribute("start", String(start));
        const taskEntries: { box: HTMLInputElement; li: HTMLLIElement }[] = [];
        let actionBar: HTMLDivElement | null = null;
        if (hasTasks) {
          actionBar = el("div", "md-task-actions");
          actionBar.hidden = true;
          const sendBtn = el("button", "md-task-send", "Send selections to Muse");
          sendBtn.type = "button";
          sendBtn.addEventListener("click", (event) => {
            if (!event.isTrusted || !opts?.onCheckSubmit) return;
            const collected = taskEntries.map(({ box, li }) => ({
              checked: box.checked,
              label: (li.dataset.taskLabel || li.textContent || "").trim(),
            }));
            actionBar!.hidden = true;
            opts.onCheckSubmit(collected);
          });
          actionBar.append(sendBtn);
        }
        for (const item of listToken.items) {
          if (hasTasks && item.task) {
            const li = el("li", `md-task-item${item.checked ? " checked" : ""}`);
            const row = el("label", "md-task-label");
            const box = el("input", "md-task-box");
            box.type = "checkbox";
            box.checked = !!item.checked;
            box.addEventListener("change", (event) => {
              if (!event.isTrusted) return;
              li.classList.toggle("checked", box.checked);
              if (actionBar) actionBar.hidden = false;
            });
            const textWrap = el("span", "md-task-text");
            const childTokens = (item.tokens ?? []).filter((t, idx) => !(idx === 0 && t.type === "checkbox"));
            build(childTokens, textWrap, open, opts);
            li.dataset.taskLabel = (textWrap.textContent ?? "").trim();
            row.append(box, textWrap);
            li.append(row);
            list.appendChild(li);
            taskEntries.push({ box, li });
          } else {
            nest("li", item.tokens, list);
          }
        }
        parent.appendChild(list);
        if (actionBar) parent.appendChild(actionBar);
        break;
      }
      case "checkbox":
        parent.appendChild(document.createTextNode((token as Tokens.Checkbox).checked ? "☑ " : "☐ "));
        break;
      case "table": {
        const table = token as Tokens.Table;
        const node = el("table");
        for (const cells of [table.header, ...table.rows]) {
          const row = el("tr");
          for (const cell of cells) nest(cells === table.header ? "th" : "td", cell.tokens, row);
          node.append(row);
        }
        const scroller = el("div", "table");
        scroller.append(node);
        parent.appendChild(scroller);
        break;
      }
      case "space":
      case "def":
        break;
      default:
        // Raw HTML and anything new: show it as written.
        parent.appendChild(document.createTextNode(token.raw));
    }
  }
}

/** Builds a live block (a widget, an artifact, a diagram, a checklist, or a
    question), or returns null to show it as plain code. `lang` is the fence's
    language and `info` is the full fence header string. */
export type UiHook = (index: number, source: string, complete: boolean, lang: string, info: string) => HTMLElement | null;

/** Fence languages a reply may draw inline instead of showing as code. */
export const LIVE = new Set(["widget", "html", "page", "artifact", "svg", "mermaid", "muse-ask", "muse-checklist", "checklist"]);

/** A fenced block is closed when its last line is a fence of its own. */
function fenceClosed(raw: string): boolean {
  const lines = raw.trimEnd().split("\n");
  return lines.length > 1 && /^ {0,3}(`{3,}|~{3,})\s*$/.test(lines[lines.length - 1]);
}

export function markdown(text: string, open: Open, ui?: UiHook, opts?: MarkdownOptions): DocumentFragment {
  const out = document.createDocumentFragment();
  const tokens = marked.lexer(text, { gfm: true, breaks: true });
  if (!ui) {
    build(tokens, out, open, opts);
    return out;
  }
  // Only a block at the top of the message is interactive: one inside a list
  // or a quote is shown as the code it is.
  let index = 0;
  let plain: Token[] = [];
  const flush = () => {
    build(plain, out, open, opts);
    plain = [];
  };
  for (const token of tokens) {
    const info = token.type === "code" ? ((token as Tokens.Code).lang ?? "").trim() : "";
    const lang = info ? info.split(/\s/)[0].toLowerCase() : "";
    if (!LIVE.has(lang)) {
      plain.push(token);
      continue;
    }
    const node = ui(index, (token as Tokens.Code).text, fenceClosed(token.raw), lang, info);
    if (!node) {
      plain.push(token);
      continue;
    }
    index++;
    flush();
    out.appendChild(node);
  }
  flush();
  return out;
}
