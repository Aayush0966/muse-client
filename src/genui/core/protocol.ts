// Reads a ```muse-ui block. The block is JSON; this turns it into a bounded
// tree of known components or says why it cannot. Nothing in the result is
// code: unknown types become a visible "unsupported" note, unknown actions are
// dropped, and anything too big or too deep is cut with a message.
//
// Forms accepted:
//   {"type":"chart","variant":"bar","data":[["A",1]]}          one component
//   [ {...}, {...} ]                                           a list (stacked)
//   {"v":1,"state":{..},"derive":{..},"ui":{...}}              a widget with state
import { actions } from "../actions/contracts";
import { CAPS, clean, KEY, safeKey } from "./clean";
import { canonical, CATALOG, known } from "./catalog";
import { LIMITS, PROTOCOL, type Doc, type Node } from "./types";
import { parse } from "../expressions/parser";

const RESERVED = new Set(["type", "id", "children", "show", "each", "as", "on", "do", "v"]);
const DOC_KEYS = new Set(["state", "derive", "persist", "title", "explain", "ui", "root", "v"]);
const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

export type Parsed = { ok: true; doc: Doc } | { ok: false; error: string };

class Reader {
  nodes = 0;
  issues: string[] = [];
  ids = new Set<string>();

  note(message: string) {
    if (this.issues.length < 20) this.issues.push(message);
  }

  node(raw: unknown, path: string, depth: number): Node | null {
    if (!isObject(raw)) {
      this.note(`${path}: a component must be an object`);
      return null;
    }
    if (depth > LIMITS.depth) {
      this.note(`${path}: nested deeper than ${LIMITS.depth} levels, left out`);
      return null;
    }
    if (++this.nodes > LIMITS.nodes) {
      if (this.nodes === LIMITS.nodes + 1) this.note(`more than ${LIMITS.nodes} components, the rest left out`);
      return null;
    }
    const given = typeof raw.type === "string" ? raw.type : "";
    const { type, set } = canonical(given);
    const supported = known(type);
    let id = typeof raw.id === "string" && KEY.test(raw.id) && safeKey(raw.id) ? raw.id : "";
    if (id && this.ids.has(id)) {
      this.note(`${path}: id "${id}" is used twice`);
      id = "";
    }
    if (!id) id = `n_${path.replace(/[^A-Za-z0-9]+/g, "_")}`;
    this.ids.add(id);

    const props: Record<string, unknown> = Object.create(null);
    for (const key of Object.keys(raw)) {
      if (RESERVED.has(key) || key === "__proto__" || key === "constructor" || key === "prototype") continue;
      props[key] = clean(raw[key]);
    }
    Object.assign(props, set);
    // Where aliases set a prop, Muse's own value wins unless it is the alias.
    const entry = supported ? CATALOG[type] : undefined;
    const children: Node[] = [];
    if (!supported) {
      this.note(`${path}: "${given.slice(0, 30) || "?"}" is not a component`);
      props.name = given.slice(0, 40);
    } else if (entry) {
      if (entry.kids && raw.children !== undefined) {
        const list = Array.isArray(raw.children) ? raw.children : [raw.children];
        list.slice(0, LIMITS.items).forEach((child, i) => {
          const n = this.node(child, `${path}.${i}`, depth + 1);
          if (n) children.push(n);
        });
      } else if (raw.children !== undefined) {
        this.note(`${path}: ${type} does not take children`);
      }
      for (const slot of entry.slots ?? []) {
        const panes = raw[slot];
        if (!Array.isArray(panes)) continue;
        props[slot] = panes.slice(0, 40).map((pane, i) => {
          const p = isObject(pane) ? pane : {};
          const out: Record<string, unknown> = Object.create(null);
          for (const key of Object.keys(p)) if (key !== "children" && key !== "__proto__" && key !== "constructor") out[key] = clean(p[key]);
          const kids = Array.isArray(p.children) ? p.children : p.children ? [p.children] : [];
          out.children = kids.slice(0, LIMITS.items).map((c, j) => this.node(c, `${path}.${slot}${i}.${j}`, depth + 1)).filter((n): n is Node => !!n);
          return out;
        });
      }
    }

    const node: Node = { type: supported ? type : "_unsupported", id, props, children, on: Object.create(null), path };
    if (typeof raw.show === "string") node.show = raw.show.slice(0, LIMITS.expr);
    else if (typeof raw.show === "boolean") node.show = String(raw.show);
    if (raw.each !== undefined && (typeof raw.each === "string" || Array.isArray(raw.each))) {
      const source = typeof raw.each === "string" ? raw.each.slice(0, LIMITS.expr) : (clean(raw.each) as unknown[]).slice(0, LIMITS.each);
      const as = typeof raw.as === "string" && safeKey(raw.as) ? raw.as : "item";
      node.each = { source, as };
    }
    if (isObject(raw.on)) {
      for (const event of Object.keys(raw.on).slice(0, 12)) {
        if (!/^[a-z]{2,20}$/.test(event)) continue;
        node.on[event] = actions(raw.on[event], this.issues, `${path}.on.${event}`);
      }
    }
    if (raw.do !== undefined) node.on.click = [...(node.on.click ?? []), ...actions(raw.do, this.issues, `${path}.do`)];
    return node;
  }
}

/** A text "a + b" is checked for syntax now, so a typo is a note, not a blank. */
function derivation(raw: unknown, reader: Reader): [string, string][] {
  const pairs: [unknown, unknown][] = Array.isArray(raw)
    ? raw.filter((p): p is unknown[] => Array.isArray(p) && p.length === 2).map((p) => [p[0], p[1]] as [unknown, unknown])
    : isObject(raw) ? Object.entries(raw) : [];
  const out: [string, string][] = [];
  for (const [name, source] of pairs.slice(0, LIMITS.derived)) {
    if (!safeKey(name) || typeof source !== "string") {
      reader.note(`derive: "${String(name).slice(0, 20)}" is not a usable name or expression`);
      continue;
    }
    try {
      parse(source);
      out.push([name, source]);
    } catch (e) {
      reader.note(`derive ${name}: ${(e as Error).message}`);
    }
  }
  return out;
}

export function parseBlock(source: string): Parsed {
  if (source.length > LIMITS.block) return { ok: false, error: `the block is larger than ${LIMITS.block / 1000} KB` };
  let json: unknown;
  try {
    json = JSON.parse(source);
  } catch (e) {
    return { ok: false, error: `not valid JSON (${(e as Error).message.slice(0, 80)})` };
  }
  const reader = new Reader();
  let tree: unknown = json;
  let head: Record<string, unknown> = {};
  if (isObject(json) && (json.ui !== undefined || json.root !== undefined) && Object.keys(json).every((k) => DOC_KEYS.has(k))) {
    head = json;
    tree = json.ui ?? json.root;
  } else if (isObject(json) && "state" in json && "type" in json) {
    // A component that also carries state: treat the state as the widget's.
    head = { state: json.state, derive: json.derive, persist: json.persist, title: json.title, explain: json.explain };
  }
  if (Array.isArray(tree)) tree = { type: "vstack", children: tree };
  if (!isObject(tree)) return { ok: false, error: "expected a component, a list of them, or {\"ui\": ...}" };
  const root = reader.node(tree, "root", 0);
  if (!root) return { ok: false, error: "nothing could be shown" };
  const v = typeof head.v === "number" ? head.v : typeof json === "object" && json !== null && typeof (json as Record<string, unknown>).v === "number" ? ((json as Record<string, unknown>).v as number) : PROTOCOL;
  if (v > PROTOCOL) reader.note(`written for a newer protocol (v${v}); parts may be missing`);
  const state: Record<string, unknown> = {};
  if (isObject(head.state)) {
    for (const key of Object.keys(head.state).slice(0, 80)) {
      const label = key.slice(0, 20);
      if (safeKey(key)) state[key] = clean(head.state[key], { ...CAPS, string: 4_000 });
      else reader.note(`state: "${label}" is not a usable name`);
    }
  }
  const doc: Doc = {
    v,
    title: typeof head.title === "string" ? head.title.slice(0, 120) : undefined,
    state,
    derive: derivation(head.derive, reader),
    persist: head.persist !== false,
    explain: typeof head.explain === "string" ? head.explain.slice(0, 1200) : undefined,
    root,
    nodes: reader.nodes,
    issues: reader.issues,
  };
  return { ok: true, doc };
}

