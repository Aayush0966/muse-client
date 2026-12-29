// Interactive checklists & input cards rendered directly inline inside chat
// (zero iframe, zero right sidebar), plus pure URL classification helpers for
// inline markdown images. Kept free of Tauri/external imports so Node's native
// TypeScript test runner can exercise every parser and formatter directly.

export type ChecklistItem = {
  id: string;
  label: string;
  detail?: string;
  defaultChecked: boolean;
  inputPlaceholder?: string;
  defaultInput?: string;
};

export type ChecklistSpec = {
  title?: string;
  subtitle?: string;
  items: ChecklistItem[];
  allowNotes: boolean;
  notesPlaceholder: string;
  submitLabel: string;
};

export type ChecklistState = {
  checked: Record<string, boolean>;
  inputs: Record<string, string>;
  notes: string;
  submitted?: boolean;
};

export type ChecklistKeep = {
  load: () => Promise<unknown>;
  save: (state: unknown, submit?: boolean) => void;
};

const MAX_ITEMS = 40;

function cleanStr(val: unknown, max = 280): string | undefined {
  if (typeof val !== "string") return undefined;
  const trimmed = val.trim();
  return trimmed ? trimmed.slice(0, max) : undefined;
}

/** Parse a ```muse-checklist or ```checklist JSON block into a normalized spec. */
export function parseChecklist(source: string): ChecklistSpec | null {
  let raw: unknown;
  try {
    raw = JSON.parse(source);
  } catch {
    return null;
  }
  if (!raw || typeof raw !== "object") return null;

  const obj = Array.isArray(raw) ? { items: raw } : (raw as Record<string, unknown>);
  const listCandidate = obj.items ?? obj.rows ?? obj.tasks ?? obj.checklist ?? obj.entries ?? obj.options;
  if (!Array.isArray(listCandidate) || listCandidate.length === 0) return null;

  const items: ChecklistItem[] = [];
  const usedIds = new Set<string>();

  for (let i = 0; i < listCandidate.length && items.length < MAX_ITEMS; i++) {
    const entry = listCandidate[i];
    if (typeof entry === "string") {
      const label = cleanStr(entry, 240);
      if (!label) continue;
      const id = `item_${items.length + 1}`;
      usedIds.add(id);
      items.push({ id, label, defaultChecked: false });
      continue;
    }
    if (!entry || typeof entry !== "object") continue;
    const row = entry as Record<string, unknown>;
    const label =
      cleanStr(row.label, 240) ??
      cleanStr(row.title, 240) ??
      cleanStr(row.text, 240) ??
      cleanStr(row.name, 240) ??
      cleanStr(row.item, 240);
    if (!label) continue;

    let baseId = cleanStr(row.id, 64)?.replace(/[^A-Za-z0-9._:-]/g, "_") || `item_${items.length + 1}`;
    if (usedIds.has(baseId)) baseId = `${baseId}_${items.length + 1}`;
    usedIds.add(baseId);

    const detail =
      cleanStr(row.detail, 320) ??
      cleanStr(row.description, 320) ??
      cleanStr(row.subtitle, 320) ??
      cleanStr(row.note, 320);

    const defaultChecked = row.checked === true || row.done === true || row.selected === true;

    let inputPlaceholder: string | undefined;
    let defaultInput: string | undefined;
    if (row.input === true) {
      inputPlaceholder = "Add value…";
    } else if (typeof row.input === "string") {
      inputPlaceholder = row.input.trim().slice(0, 140) || "Add value…";
      defaultInput = cleanStr(row.value, 240) ?? cleanStr(row.default, 240);
    } else if (row.input && typeof row.input === "object") {
      const inp = row.input as Record<string, unknown>;
      inputPlaceholder = cleanStr(inp.placeholder, 140) ?? cleanStr(inp.label, 140) ?? "Add value…";
      defaultInput = cleanStr(inp.default, 240) ?? cleanStr(inp.value, 240);
    } else if (typeof row.inputPlaceholder === "string") {
      inputPlaceholder = cleanStr(row.inputPlaceholder, 140) ?? "Add value…";
      defaultInput = cleanStr(row.value, 240) ?? cleanStr(row.default, 240);
    }

    items.push({
      id: baseId,
      label,
      detail,
      defaultChecked,
      inputPlaceholder,
      defaultInput,
    });
  }

  if (items.length === 0) return null;

  const title = cleanStr(obj.title, 120) ?? cleanStr(obj.heading, 120);
  const subtitle = cleanStr(obj.subtitle, 240) ?? cleanStr(obj.description, 240);
  const allowNotes = obj.allowNotes !== false && obj.notes !== false;
  const notesPlaceholder =
    cleanStr(obj.notesPlaceholder, 140) ??
    (typeof obj.notes === "string" ? cleanStr(obj.notes, 140) : undefined) ??
    "Add notes or extra inputs (optional)…";
  const submitLabel = cleanStr(obj.submitLabel, 48) ?? "Send to Muse";

  return {
    title,
    subtitle,
    items,
    allowNotes,
    notesPlaceholder,
    submitLabel,
  };
}

export function initialChecklistState(spec: ChecklistSpec, saved?: unknown): ChecklistState {
  const checked: Record<string, boolean> = {};
  const inputs: Record<string, string> = {};
  for (const item of spec.items) {
    checked[item.id] = item.defaultChecked;
    if (item.inputPlaceholder !== undefined) {
      inputs[item.id] = item.defaultInput ?? "";
    }
  }
  let notes = "";
  let submitted = false;
  if (saved && typeof saved === "object") {
    const s = saved as Record<string, unknown>;
    if (s.checked && typeof s.checked === "object") {
      const sc = s.checked as Record<string, unknown>;
      for (const item of spec.items) {
        if (typeof sc[item.id] === "boolean") checked[item.id] = sc[item.id] as boolean;
      }
    }
    if (s.inputs && typeof s.inputs === "object") {
      const si = s.inputs as Record<string, unknown>;
      for (const item of spec.items) {
        if (typeof si[item.id] === "string") inputs[item.id] = (si[item.id] as string).slice(0, 500);
      }
    }
    if (typeof s.notes === "string") notes = s.notes.slice(0, 1000);
    if (s.submitted === true) submitted = true;
  }
  return { checked, inputs, notes, submitted };
}

/** Format the user's checklist selections and inputs into a clear reply for Muse. */
export function formatChecklistAnswer(spec: ChecklistSpec, state: ChecklistState): string {
  const doneCount = spec.items.filter((item) => !!state.checked[item.id]).length;
  const heading = spec.title
    ? `${spec.title} (${doneCount}/${spec.items.length} selected)`
    : `Checklist response (${doneCount}/${spec.items.length} selected)`;
  const lines = [heading];
  for (const item of spec.items) {
    const mark = state.checked[item.id] ? "[x]" : "[ ]";
    const typed = (state.inputs[item.id] ?? "").trim();
    lines.push(typed ? `- ${mark} ${item.label}: ${typed}` : `- ${mark} ${item.label}`);
  }
  const notes = state.notes.trim();
  if (notes) {
    lines.push(`Notes: ${notes}`);
  }
  return lines.join("\n");
}

export type ClassifiedImage =
  | { kind: "tunnel"; path: string }
  | { kind: "direct"; url: string };

/** Classify and validate an image reference from markdown `![alt](src)` or file attachments.
    Returns null for unsafe schemes (`javascript:`, `data:text/html`, path traversal, etc.). */
export function classifyImageSource(raw: string): ClassifiedImage | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;

  if (/^data:image\/(?:png|jpe?g|gif|webp|avif|bmp|x-icon|vnd\.microsoft\.icon|svg\+xml)(?:;[a-z0-9=+-]+)*,/i.test(trimmed)) {
    return { kind: "direct", url: trimmed };
  }

  const hasTraversal = (p: string) => {
    try {
      const decoded = decodeURIComponent(p);
      return decoded.includes("\0") || decoded.split("/").some((seg) => seg === "..");
    } catch {
      return true;
    }
  };

  if (trimmed.startsWith("sandbox://")) {
    const rest = trimmed.slice("sandbox://".length).replace(/^\/+/, "");
    if (!rest || hasTraversal(rest)) return null;
    return { kind: "tunnel", path: `sandbox://${rest}` };
  }

  if (trimmed.startsWith("local://")) {
    const rest = trimmed.slice("local://".length);
    if (!rest || hasTraversal(rest)) return null;
    return { kind: "tunnel", path: trimmed };
  }

  if (trimmed.startsWith("https://") || trimmed.startsWith("http://")) {
    try {
      const parsed = new URL(trimmed);
      if (parsed.pathname.startsWith("/media/raw/")) {
        const rest = parsed.pathname.slice("/media/raw/".length);
        if (!rest || hasTraversal(rest)) return null;
        return { kind: "tunnel", path: `sandbox://${rest}` };
      }
      return { kind: "direct", url: parsed.href };
    } catch {
      return null;
    }
  }

  if (
    trimmed.startsWith("workspace/") ||
    trimmed.startsWith("/workspace/") ||
    trimmed.startsWith("/media/raw/") ||
    trimmed.startsWith("media/raw/")
  ) {
    const clean = trimmed.replace(/^\/+/, "").replace(/^media\/raw\//, "");
    if (!clean || hasTraversal(clean)) return null;
    return { kind: "tunnel", path: `sandbox://${clean}` };
  }

  return null;
}

function dom<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className = "",
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/** Build the interactive checklist DOM card right inside the chat message. */
export function checklistView(
  spec: ChecklistSpec,
  keep: ChecklistKeep | null,
  answered: string | null,
  send: (text: string) => void,
): HTMLElement {
  let state = initialChecklistState(spec);
  let locked = answered !== null;

  const card = dom("section", `checklist-card${locked ? " answered" : ""}`);
  const head = dom("div", "cl-head");
  const titleWrap = dom("div", "cl-titles");
  titleWrap.append(dom("strong", "cl-title", spec.title || "Checklist"));
  if (spec.subtitle) titleWrap.append(dom("p", "cl-sub", spec.subtitle));
  const badge = dom("span", "cl-badge");
  head.append(titleWrap, badge);

  const progressTrack = dom("div", "cl-progress");
  const progressFill = dom("span", "cl-progress-fill");
  progressTrack.append(progressFill);

  const list = dom("div", "cl-list");
  const checkboxes = new Map<string, HTMLInputElement>();
  const textInputs = new Map<string, HTMLInputElement>();
  const rows = new Map<string, HTMLElement>();

  const persist = () => {
    keep?.save(state, false);
  };

  const toggleAllBtn = dom("button", "cl-util", "Select all");
  toggleAllBtn.type = "button";
  const resetBtn = dom("button", "cl-util", "Reset");
  resetBtn.type = "button";
  const submitBtn = dom("button", "cl-send", spec.submitLabel);
  submitBtn.type = "button";
  const editBtn = dom("button", "cl-util cl-edit", "Edit & resend");
  editBtn.type = "button";
  const statusNote = dom("span", "cl-status");

  let notesInput: HTMLInputElement | null = null;

  const syncUI = () => {
    const total = spec.items.length;
    let selected = 0;
    for (const item of spec.items) {
      const isChecked = !!state.checked[item.id];
      if (isChecked) selected++;
      const box = checkboxes.get(item.id);
      if (box) {
        box.checked = isChecked;
        box.disabled = locked;
      }
      const row = rows.get(item.id);
      if (row) row.classList.toggle("checked", isChecked);
      const inp = textInputs.get(item.id);
      if (inp) {
        const val = state.inputs[item.id] ?? "";
        if (inp.value !== val) inp.value = val;
        inp.disabled = locked;
      }
    }
    if (notesInput) {
      if (notesInput.value !== state.notes) notesInput.value = state.notes;
      notesInput.disabled = locked;
    }
    badge.textContent = `${selected} / ${total}`;
    const pct = total > 0 ? Math.round((selected / total) * 100) : 0;
    progressFill.style.width = `${pct}%`;
    toggleAllBtn.textContent = selected === total ? "Clear all" : "Select all";
    toggleAllBtn.hidden = locked;
    resetBtn.hidden = locked;
    submitBtn.hidden = locked;
    editBtn.hidden = !locked;
    card.classList.toggle("answered", locked);
    statusNote.textContent = locked ? "Sent to Muse" : "";
    statusNote.hidden = !locked;
  };

  for (const item of spec.items) {
    const row = dom("div", "cl-row");
    const labelEl = dom("label", "cl-main");
    const box = dom("input", "cl-box");
    box.type = "checkbox";
    box.checked = !!state.checked[item.id];
    box.addEventListener("change", (event) => {
      if (!event.isTrusted || locked) return;
      state.checked[item.id] = box.checked;
      syncUI();
      persist();
    });

    const copy = dom("span", "cl-copy");
    copy.append(dom("b", "", item.label));
    if (item.detail) copy.append(dom("small", "", item.detail));
    labelEl.append(box, copy);
    row.append(labelEl);

    if (item.inputPlaceholder !== undefined) {
      const inp = dom("input", "cl-input");
      inp.type = "text";
      inp.placeholder = item.inputPlaceholder;
      inp.maxLength = 500;
      inp.value = state.inputs[item.id] ?? "";
      inp.addEventListener("input", () => {
        if (locked) return;
        state.inputs[item.id] = inp.value;
        if (inp.value.trim() && !state.checked[item.id]) {
          state.checked[item.id] = true;
        }
        syncUI();
        persist();
      });
      inp.addEventListener("keydown", (event) => {
        if (event.key === "Enter" && !event.isComposing && !locked) {
          event.preventDefault();
          submitBtn.click();
        }
      });
      textInputs.set(item.id, inp);
      row.append(inp);
    }

    checkboxes.set(item.id, box);
    rows.set(item.id, row);
    list.append(row);
  }

  card.append(head, progressTrack, list);

  if (spec.allowNotes) {
    const notes = dom("input", "cl-notes");
    notes.type = "text";
    notes.placeholder = spec.notesPlaceholder;
    notes.maxLength = 1000;
    notes.addEventListener("input", () => {
      if (locked) return;
      state.notes = notes.value;
      persist();
    });
    notes.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && !event.isComposing && !locked) {
        event.preventDefault();
        submitBtn.click();
      }
    });
    notesInput = notes;
    card.append(notes);
  }

  toggleAllBtn.addEventListener("click", (event) => {
    if (!event.isTrusted || locked) return;
    const allChecked = spec.items.every((item) => !!state.checked[item.id]);
    for (const item of spec.items) state.checked[item.id] = !allChecked;
    syncUI();
    persist();
  });

  resetBtn.addEventListener("click", (event) => {
    if (!event.isTrusted || locked) return;
    state = initialChecklistState(spec);
    syncUI();
    persist();
  });

  submitBtn.addEventListener("click", (event) => {
    if (!event.isTrusted || locked) return;
    state.submitted = true;
    locked = true;
    syncUI();
    persist();
    send(formatChecklistAnswer(spec, state));
  });

  editBtn.addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    state.submitted = false;
    locked = false;
    syncUI();
    persist();
  });

  const foot = dom("div", "cl-foot");
  const left = dom("div", "cl-tools");
  left.append(toggleAllBtn, resetBtn, statusNote);
  const right = dom("div", "cl-actions");
  right.append(editBtn, submitBtn);
  foot.append(left, right);
  card.append(foot);

  syncUI();

  if (keep) {
    void keep
      .load()
      .then((saved) => {
        if (!saved) return;
        state = initialChecklistState(spec, saved);
        if (state.submitted && answered === null) locked = true;
        syncUI();
      })
      .catch(() => {});
  }

  return card;
}

/** A caption comes from the author. Storage paths and download names stay in file actions. */
export function imageCaption(alt: string, src: string, filename: string): string {
  const text = alt.trim();
  if (text === filename || text === src.trim() || /^(?:https?:\/\/|sandbox:|local:|data:image\/|\/media\/raw\/|ga-child-tool-)/i.test(text)) return "";
  return text;
}
