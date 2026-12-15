// The component registry. Definitions live in family files that are fetched
// the first time a block uses one of their components, so the chat page
// carries none of the chart, diagram or game code until it is needed.
import { CATALOG } from "./catalog";
import type { ComponentDef, Family } from "./types";

const defs = new Map<string, ComponentDef>();

const FAMILIES: Record<Family, () => Promise<{ defs: ComponentDef[] }>> = {
  layout: () => import("../components/layout"),
  charts: () => import("../components/charts"),
  controls: () => import("../components/controls"),
  diagrams: () => import("../components/diagrams"),
  calculators: () => import("../components/calculators"),
  developer: () => import("../components/developer"),
  learning: () => import("../components/learning"),
  entertainment: () => import("../components/entertainment"),
  productivity: () => import("../components/productivity"),
  system: () => import("../components/system"),
  media: () => import("../components/media"),
};

const loading = new Map<Family, Promise<void>>();

function load(family: Family): Promise<void> {
  let p = loading.get(family);
  if (!p) {
    p = FAMILIES[family]().then((m) => {
      for (const def of m.defs) {
        if (CATALOG[def.type]?.family !== def.family) console.warn(`genui: ${def.type} is not listed in the catalog for ${def.family}`);
        defs.set(def.type, def);
      }
    });
    p.catch(() => loading.delete(family));
    loading.set(family, p);
  }
  return p;
}

/** Make sure the families of these component types are loaded. */
export async function ensure(types: Iterable<string>): Promise<void> {
  const need = new Set<Family>();
  for (const type of types) {
    const entry = CATALOG[type];
    if (entry && !defs.has(type)) need.add(entry.family);
  }
  await Promise.all([...need].map(load));
}

export const getDef = (type: string): ComponentDef | undefined => defs.get(type);

/** Everything, for the playground and docs. */
export async function all(): Promise<ComponentDef[]> {
  await Promise.all((Object.keys(FAMILIES) as Family[]).map(load));
  return [...defs.values()];
}

/** The component families (and so chunks) fetched so far. */
export const loaded = (): Family[] => [...new Set([...defs.values()].map((d) => d.family))];

/** For a family's own file: declare one definition. Title, summary and family
    come from the catalog, so they are written once. */
export function define(def: Omit<ComponentDef, "title" | "summary" | "family" | "version"> & { version?: number }): ComponentDef {
  const entry = CATALOG[def.type];
  if (!entry) throw new Error(`genui: ${def.type} is not in the catalog`);
  return { version: 1, ...def, title: entry.title, summary: entry.summary, family: entry.family };
}
