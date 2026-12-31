export type Session = {
  id: string;
  title: string | null;
  unread: number | null;
  working?: boolean;
  open?: boolean;
  has_unread?: boolean;
  temporary?: boolean;
};

type ChatCategory = "chats" | "pill" | "meetings" | "asked" | "workflows";
export type CategoryFilter = "all" | ChatCategory;

export const CATEGORY_ORDER: readonly ChatCategory[] = ["chats", "pill", "meetings", "asked", "workflows"];
export const CATEGORY_LABELS: Record<CategoryFilter, string> = {
  all: "All chats",
  chats: "Chats",
  pill: "Pill",
  meetings: "Meetings",
  asked: "Asked",
  workflows: "Workflows",
};
/** One open chat, as the backend's tab strip describes it. */
export type ChatTab = {
  session: string | null;
  title: string;
  working: boolean;
  phase?: "idle" | "working" | "waiting" | "reconnecting" | "error";
  unread: boolean;
  active: boolean;
  temporary?: boolean;
};
function classifySession(name: string): ChatCategory {
  const title = name.trim();
  if (/^pill(?:\s*·|\s|$)/i.test(title)) return "pill";
  if (/^meeting(?:\s*·|\s|:|$)/i.test(title)) return "meetings";
  if (/^asked\s+by\b/i.test(title)) return "asked";
  if (/^workflow(?:\s*·|\s|:|$)/i.test(title)) return "workflows";
  return "chats";
}

export const PAGE_SIZE = 40;

export type Conversation = {
  id: string;
  title: string;
  category: ChatCategory | "main";
  phase: ChatTab["phase"];
  unread: boolean;
  open: boolean;
  temporary: boolean;
  active: boolean;
};

/** Live tabs override stale list state. A newly created chat can be open
 * before the server includes it in the history. Keep server order otherwise. */
export function conversations(sessions: Session[], tabs: ChatTab[], current: string | null): Conversation[] {
  const byId = new Map(sessions.map(s => [s.id, s]));
  const items: Conversation[] = [];
  function add(id: string, tab?: ChatTab) {
    const s = byId.get(id);
    const active = id === (current ?? "");
    const temporary = !!(tab?.temporary ?? s?.temporary);
    const title = !id ? "Main chat" : temporary ? "Temporary chat" : s?.title || tab?.title || "New chat";
    items.push({
      id, title, active, temporary,
      category: id ? classifySession(title) : "main",
      open: !!tab || active,
      phase: tab?.phase ?? ((tab ? tab.working : s?.working) ? "working" : "idle"),
      unread: !active && (tab ? tab.unread : !!s?.has_unread || (s?.unread ?? 0) > 0),
    });
    byId.delete(id);
  }
  add("", tabs.find(t => !t.session));
  for (const tab of tabs) if (tab.session) add(tab.session, tab);
  if (current && !tabs.some(t => t.session === current)) add(current);
  for (const id of byId.keys()) add(id);
  return items;
}

export function filterConversations(
  items: Conversation[], category: CategoryFilter, text: string, selecting: boolean,
  projects: ReadonlyMap<string, string>, project: string,
) {
  const query = text.trim().toLowerCase();
  const counts = { all: 0, chats: 0, pill: 0, meetings: 0, asked: 0, workflows: 0 };
  const eligible = items.filter(item => {
    if (selecting && (!item.id || item.temporary)) return false;
    if (project && projects.get(item.id) !== project) return false;
    counts.all++;
    if (item.category !== "main") counts[item.category]++;
    return true;
  });
  const active = counts[category] ? category : "all";
  const matches = eligible.filter(item => {
    if (active !== "all" && item.category !== active) return false;
    const kind = item.category === "main" ? "Main" : CATEGORY_LABELS[item.category];
    return !query || [item.title, kind, projects.get(item.id)].some(value => value?.toLowerCase().includes(query));
  });
  return { active, counts, matches };
}
