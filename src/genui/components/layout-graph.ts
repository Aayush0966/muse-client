// Placing the nodes of a diagram: layers for flows, trees and architectures,
// rings for mind maps, a relaxed spring layout for networks. Plain arithmetic
// on a bounded graph (at most 120 nodes).
export type GNode = { id: string; label: string; detail?: string; shape: string; group: string; fields?: string[]; w: number; h: number; x: number; y: number };
export type GEdge = { from: string; to: string; label?: string; dashed?: boolean };

export const MOST_NODES = 120;

/** Size a node to its text: wrapped label lines, and fields for table nodes. */
export function size(n: GNode) {
  const lines = wrap(n.label, 22);
  const longest = Math.max(...lines.map((l) => l.length), ...(n.fields ?? []).map((f) => f.length + 2), 4);
  n.w = Math.max(n.shape === "circle" ? 56 : 84, Math.min(240, longest * 7 + 28));
  n.h = n.fields?.length ? 30 + n.fields.length * 18 + 6 : Math.max(36, lines.length * 17 + 18);
  if (n.shape === "diamond") {
    n.w = Math.min(260, n.w * 1.35);
    n.h = Math.max(n.h * 1.3, 48);
  }
  if (n.shape === "circle") n.w = n.h = Math.max(n.w, n.h);
}

export function wrap(text: string, width: number): string[] {
  const words = text.split(/\s+/).filter(Boolean);
  const lines: string[] = [];
  let line = "";
  for (const w of words) {
    if (line && (line + " " + w).length > width) {
      lines.push(line);
      line = w;
    } else line = line ? `${line} ${w}` : w;
  }
  if (line) lines.push(line);
  return lines.slice(0, 3).map((l, i, all) => (i === 2 && all.length === 3 && words.join(" ").length > lines.join(" ").length ? `${l.slice(0, width - 1)}…` : l.slice(0, width + 4)));
}

/** Layers by longest path from the sources; cycles are cut where they close. */
export function layered(nodes: GNode[], edges: GEdge[], dir: "down" | "right", gap = 36) {
  const index = new Map(nodes.map((n, i) => [n.id, i]));
  const out = nodes.map(() => [] as number[]);
  const incoming = nodes.map(() => 0);
  const state = nodes.map(() => 0);
  const keep: [number, number][] = [];
  const visit = (u: number, adj: number[][]) => {
    state[u] = 1;
    for (const v of adj[u]) {
      if (state[v] === 1) continue;
      keep.push([u, v]);
      if (state[v] === 0) visit(v, adj);
    }
    state[u] = 2;
  };
  const adj = nodes.map(() => [] as number[]);
  for (const e of edges) {
    const a = index.get(e.from);
    const b = index.get(e.to);
    if (a !== undefined && b !== undefined && a !== b) adj[a].push(b);
  }
  for (let i = 0; i < nodes.length; i++) if (state[i] === 0) visit(i, adj);
  for (const [a, b] of keep) {
    out[a].push(b);
    incoming[b]++;
  }
  const layer = nodes.map(() => 0);
  const queue = nodes.map((_, i) => i).filter((i) => incoming[i] === 0);
  const left = [...incoming];
  for (let q = 0; q < queue.length; q++) {
    const u = queue[q];
    for (const v of out[u]) {
      layer[v] = Math.max(layer[v], layer[u] + 1);
      if (--left[v] === 0) queue.push(v);
    }
  }
  const depth = Math.max(0, ...layer);
  const rows: number[][] = Array.from({ length: depth + 1 }, () => []);
  nodes.forEach((_, i) => rows[layer[i]].push(i));
  // Order inside layers: a few passes pulling nodes toward their neighbours.
  const pos = nodes.map(() => 0);
  rows.forEach((r) => r.forEach((n, k) => (pos[n] = k)));
  const parents = nodes.map(() => [] as number[]);
  for (const [a, b] of keep) parents[b].push(a);
  for (let pass = 0; pass < 3; pass++) {
    for (let l = 1; l <= depth; l++) {
      const mean = (n: number) => (parents[n].length ? parents[n].reduce((s, p) => s + pos[p], 0) / parents[n].length : pos[n]);
      rows[l].sort((a, b) => mean(a) - mean(b) || a - b);
      rows[l].forEach((n, k) => (pos[n] = k));
    }
  }
  const across = dir === "down" ? (n: GNode) => n.w : (n: GNode) => n.h;
  const along = dir === "down" ? (n: GNode) => n.h : (n: GNode) => n.w;
  const widths = rows.map((r) => r.reduce((s, i) => s + across(nodes[i]) + gap, -gap));
  const widest = Math.max(...widths, 0);
  let cursor = 0;
  rows.forEach((r, l) => {
    const tall = Math.max(...r.map((i) => along(nodes[i])), 0);
    let at = (widest - widths[l]) / 2;
    for (const i of r) {
      const n = nodes[i];
      const a = at + across(n) / 2;
      const b = cursor + tall / 2;
      n.x = dir === "down" ? a : b;
      n.y = dir === "down" ? b : a;
      at += across(n) + gap;
    }
    cursor += tall + gap * 1.5;
  });
}

/** Rings around a root, each branch given a slice of the circle. */
export function radial(nodes: GNode[], edges: GEdge[], rootId: string) {
  const kids = new Map<string, string[]>();
  for (const e of edges) kids.set(e.from, [...(kids.get(e.from) ?? []), e.to]);
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const count = (id: string, seen = new Set<string>()): number => {
    if (seen.has(id)) return 1;
    seen.add(id);
    const k = kids.get(id) ?? [];
    return k.length ? k.reduce((s, c) => s + count(c, seen), 0) : 1;
  };
  const place = (id: string, a0: number, a1: number, level: number, seen: Set<string>) => {
    const n = byId.get(id);
    if (!n || seen.has(id)) return;
    seen.add(id);
    const mid = (a0 + a1) / 2;
    n.x = Math.cos(mid) * level * 150;
    n.y = Math.sin(mid) * level * 92;
    const k = kids.get(id) ?? [];
    const total = k.reduce((s, c) => s + count(c), 0) || 1;
    let a = a0;
    for (const c of k) {
      const span = ((a1 - a0) * count(c)) / total;
      place(c, a, a + span, level + 1, seen);
      a += span;
    }
  };
  const root = byId.get(rootId);
  if (root) {
    root.x = root.y = 0;
    const k = kids.get(rootId) ?? [];
    const total = k.reduce((s, c) => s + count(c), 0) || 1;
    let a = -Math.PI / 2;
    const seen = new Set([rootId]);
    for (const c of k) {
      const span = (Math.PI * 2 * count(c)) / total;
      place(c, a, a + span, 1, seen);
      a += span;
    }
  }
}

/** A deterministic spring layout: linked nodes pull together, all push apart. */
export function springs(nodes: GNode[], edges: GEdge[]) {
  const n = nodes.length;
  nodes.forEach((node, i) => {
    const a = (i / n) * Math.PI * 2;
    node.x = Math.cos(a) * 160;
    node.y = Math.sin(a) * 110;
  });
  const index = new Map(nodes.map((x, i) => [x.id, i]));
  for (let step = 0; step < 140; step++) {
    const fx = new Array(n).fill(0);
    const fy = new Array(n).fill(0);
    for (let i = 0; i < n; i++) {
      for (let j = i + 1; j < n; j++) {
        const dx = nodes[i].x - nodes[j].x || 0.01;
        const dy = nodes[i].y - nodes[j].y || 0.01;
        const d2 = dx * dx + dy * dy + 0.1;
        const f = 9000 / d2;
        const d = Math.sqrt(d2);
        fx[i] += (dx / d) * f; fy[i] += (dy / d) * f;
        fx[j] -= (dx / d) * f; fy[j] -= (dy / d) * f;
      }
    }
    for (const e of edges) {
      const a = index.get(e.from);
      const b = index.get(e.to);
      if (a === undefined || b === undefined) continue;
      const dx = nodes[b].x - nodes[a].x;
      const dy = nodes[b].y - nodes[a].y;
      const d = Math.sqrt(dx * dx + dy * dy) || 1;
      const f = (d - 130) * 0.04;
      fx[a] += (dx / d) * f; fy[a] += (dy / d) * f;
      fx[b] -= (dx / d) * f; fy[b] -= (dy / d) * f;
    }
    const cool = 1 - step / 160;
    for (let i = 0; i < n; i++) {
      nodes[i].x += Math.max(-14, Math.min(14, fx[i])) * cool;
      nodes[i].y += Math.max(-14, Math.min(14, fy[i])) * cool;
    }
  }
}
