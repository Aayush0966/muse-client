// Muse GenUI: the shapes shared by every module. Everything Muse writes is
// untrusted data; these types describe what is left after validation.

/** The protocol version this build reads. A block may say `"v": 1`; a newer
    number than this still renders (unknown parts are dropped, never run). */
export const PROTOCOL = 1;

/** Hard limits. Anything over them is cut or refused, never rendered. */
export const LIMITS = {
  /** Source bytes of one block. */
  block: 64_000,
  /** Blocks rendered in one message. */
  blocks: 12,
  nodes: 300,
  depth: 8,
  /** Items in one array of a prop. */
  items: 400,
  string: 20_000,
  /** Items one `each` repeats. */
  each: 60,
  /** Serialised persisted state. */
  state: 48_000,
  /** Derived values in one block. */
  derived: 40,
  /** Characters of an expression. */
  expr: 400,
  /** Nodes in an expression. */
  exprNodes: 160,
  /** Steps one evaluation may take. */
  steps: 6_000,
  /** Rows kept in a table or log. */
  rows: 5_000,
} as const;

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

export type Family =
  | "layout"
  | "charts"
  | "controls"
  | "diagrams"
  | "calculators"
  | "developer"
  | "learning"
  | "entertainment"
  | "productivity"
  | "system"
  | "media";

/** How much the user's computer is touched. */
export type Reach = "local" | "read" | "privileged";

/** One action, after validation. See actions/contracts.ts. */
export type Action = { kind: string; [key: string]: unknown };

export interface Node {
  type: string;
  id: string;
  props: Record<string, unknown>;
  children: Node[];
  /** Expression: shown while truthy. */
  show?: string;
  /** Repeat this node for each item of the expression or inline list. */
  each?: { source: unknown; as: string };
  on: Record<string, Action[]>;
  /** Where it is in the block, for messages: "root.1.0". */
  path: string;
}

export interface Doc {
  v: number;
  title?: string;
  /** Initial values of the shared state. */
  state: Record<string, unknown>;
  /** Derived values in order: name, expression. */
  derive: [string, string][];
  /** Keep state between visits (default on). */
  persist: boolean;
  /** One short explanation shown on request. */
  explain?: string;
  root: Node;
  nodes: number;
  issues: string[];
}

/** What a prop may be. */
export type PropSpec = {
  t: "str" | "num" | "bool" | "enum" | "arr" | "obj" | "any" | "node" | "nodes";
  d?: unknown;
  min?: number;
  max?: number;
  of?: readonly string[];
  doc?: string;
};

export type Props = Record<string, PropSpec>;

/** Where data of a component comes from. */
export type Source = "inline" | "local" | "app" | "ref";

export interface ComponentDef {
  type: string;
  family: Family;
  /** Bumped when the props change in a way old saved state could not follow. */
  version: number;
  title: string;
  summary: string;
  props: Props;
  /** Props holding arrays of `{..., children: Node[]}` panes. */
  slots?: string[];
  events?: string[];
  /** The component keeps a value in the shared state under its bind key. */
  binds?: boolean;
  /** Reads a data source. */
  data?: Source[];
  reach?: Reach;
  /** Element tag of the root (default div). */
  tag?: keyof HTMLElementTagNameMap;
  /** Shown in the widget's toolbar. */
  tools?: ("reset" | "refresh" | "data")[];
  /** One valid spec, for the playground and the docs. */
  example: Record<string, unknown>;
  render: (ctx: Ctx) => void;
}

export interface Issue {
  path: string;
  message: string;
}

/** What the surrounding page offers a widget. Nothing here reaches the
    privileged app except through these calls. */
export interface Host {
  account: string;
  session: string | null;
  message: string;
  mode: "chat" | "workspace" | "playground";
  /** Open a web link (the chat opens it as a tab). */
  open: (url: string) => void;
  /** A file Muse made, as an object URL. */
  loadFile?: (path: string) => Promise<string>;
  viewFile?: (path: string) => void;
  /** Put a message in the chat as the user. Resolves false when refused. */
  send?: (text: string, replyTo: string | null) => Promise<boolean>;
  /** The widget grew or shrank: keep the scroll position sensible. */
  resized?: () => void;
  /** A plain notice outside the widget. */
  notice?: (text: string) => void;
  /** Privileged actions need the chat that owns them. */
  canAct: boolean;
  /** Values to start from when nothing is saved yet (a pinned copy keeps what it had). */
  seed?: Record<string, unknown>;
  /** Playground only: system readings are made up, and labelled so. */
  simulate?: boolean;
  /** Save this widget to the workspace. Resolves false when refused. */
  pin?: (info: { title: string; source: string; state: Record<string, unknown>; index: number }) => Promise<boolean>;
}

export interface Scope {
  get(name: string): unknown;
  has(name: string): boolean;
}

export interface Ctx {
  node: Node;
  def: ComponentDef;
  el: HTMLElement;
  host: Host;
  widget: WidgetApi;
  scope: Scope;
  /** A prop, evaluated and checked against its spec. Tracked in an effect. */
  p<T = unknown>(name: string): T;
  /** The raw, unevaluated prop. */
  raw(name: string): unknown;
  /** Re-run `fn` whenever the state it read changes. Ends with the node. */
  effect(fn: () => void): void;
  onCleanup(fn: () => void): void;
  /** The shared state key this node reads and writes. */
  key: string;
  /** Fill the `{{ }}` of a text in this node's scope. */
  text(raw: unknown): string;
  get(key: string): unknown;
  set(key: string, value: unknown): void;
  /** Run the actions of an event of this node. */
  emit(event: string, extra?: Record<string, unknown>): void;
  /** Render nodes into `into`. */
  mount(nodes: Node[], into: HTMLElement, scope?: Scope): void;
  /** True while on screen and the page is visible. */
  visible(): boolean;
  /** Run `fn` whenever the node becomes visible or hidden (check `visible()`). */
  onVisible(fn: () => void): void;
  /** A timer that stops while hidden and when the node ends. */
  every(ms: number, fn: () => void): void;
  /** What "Copy data" and "Export" give for this node (rows, series...). */
  exporter(fn: () => unknown): void;
  /** A source's latest result, following it while visible. */
  data(source: unknown, kind: string | undefined, every: number, cb: (r: DataResult) => void): void;
}

export interface WidgetApi {
  doc: Doc;
  host: Host;
  state: StoreApi;
  /** Ask Muse, copy and the like that need the page. */
  run(actions: Action[], scope: Scope, from: Node, extra?: Record<string, unknown>): void;
  reset(): void;
  refresh(): void;
  /** The widget grew or shrank. */
  resized(): void;
  visible(): boolean;
  /** Node ids that exist. */
  ids: Set<string>;
  prefs: () => import("../preferences/prefs").Prefs;
}

export interface StoreApi {
  get(key: string): unknown;
  set(key: string, value: unknown): void;
  has(key: string): boolean;
  /** Set a value only when there is none yet (a control's starting value). */
  seed(key: string, value: unknown): void;
  snapshot(): Record<string, unknown>;
}

export type DataResult = {
  state: "loading" | "live" | "cached" | "stale" | "simulated" | "unavailable" | "error";
  value?: unknown;
  reason?: string;
  at: number;
};
