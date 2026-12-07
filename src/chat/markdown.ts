// Markdown to DOM nodes. The text comes from Muse, which reads untrusted web
// pages, so nothing is ever parsed as HTML: marked only splits it into
// tokens and every piece of text is set as text. Remote images are links, so
// showing a message never contacts a server.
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

const NAMED: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " " };

function decode(text: string): string {
  return text.replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (whole, name: string) => {
    if (name[0] !== "#") return NAMED[name.toLowerCase()] ?? whole;
    const code = name[1].toLowerCase() === "x" ? parseInt(name.slice(2), 16) : Number(name.slice(1));
    return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : whole;
  });
}

function link(href: string, open: Open): HTMLAnchorElement {
  const a = el("a");
  a.href = "#";
  a.title = href;
  a.addEventListener("click", (event) => {
    event.preventDefault();
    // A script (a bridge agent) must not open files in the computer's programs.
    if (href.startsWith("sandbox://") && !event.isTrusted) return;
    open(href);
  });
  return a;
}

/** A button that puts `text` on the clipboard and says how it went. */
export function copyButton(text: string): HTMLButtonElement {
  const copy = el("button", "", "Copy");
  copy.type = "button";
  copy.addEventListener("click", () => {
    navigator.clipboard.writeText(text).then(
      () => (copy.textContent = "Copied"),
      () => (copy.textContent = "Select and copy"),
    );
  });
  return copy;
}

function codeBlock(code: string, language: string): HTMLElement {
  const wrap = el("div", "code");
  const head = el("div", "code-head");
  head.append(el("span", "", language || "Code"), copyButton(code));
  const pre = el("pre");
  pre.append(el("code", "", code));
  wrap.append(head, pre);
  return wrap;
}

function build(tokens: Token[], parent: Node, open: Open) {
  const nest = (tag: keyof HTMLElementTagNameMap, children: Token[] | undefined, into = parent) => {
    const node = el(tag);
    build(children ?? [], node, open);
    into.appendChild(node);
    return node;
  };
  for (const token of tokens) {
    switch (token.type) {
      case "paragraph":
        nest("p", token.tokens);
        break;
      case "heading":
        nest((token as Tokens.Heading).depth < 3 ? "h2" : "h3", token.tokens);
        break;
      case "text":
        if ("tokens" in token && token.tokens) build(token.tokens, parent, open);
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
        parent.appendChild(codeBlock(token.text, ((token as Tokens.Code).lang ?? "").split(/\s/)[0]));
        break;
      case "br":
        parent.appendChild(el("br"));
        break;
      case "hr":
        parent.appendChild(el("hr"));
        break;
      case "blockquote":
        nest("blockquote", token.tokens);
        break;
      case "link": {
        const a = link(token.href, open);
        build(token.tokens ?? [], a, open);
        parent.appendChild(a);
        break;
      }
      case "image": {
        // Files on Muse's computer are listed under the message.
        if (token.href.startsWith("sandbox://")) break;
        const a = link(token.href, open);
        a.textContent = `Image: ${token.text || token.href}`;
        parent.appendChild(a);
        break;
      }
      case "list": {
        const list = el((token as Tokens.List).ordered ? "ol" : "ul");
        const start = (token as Tokens.List).start;
        if (typeof start === "number" && start !== 1) list.setAttribute("start", String(start));
        for (const item of (token as Tokens.List).items) nest("li", item.tokens, list);
        parent.appendChild(list);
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

export function markdown(text: string, open: Open): DocumentFragment {
  const out = document.createDocumentFragment();
  build(marked.lexer(text, { gfm: true, breaks: true }), out, open);
  return out;
}
