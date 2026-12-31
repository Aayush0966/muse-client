export interface UndoSnapshot {
  value: string;
  start: number;
  end: number;
}

export interface UndoRecordOptions {
  force?: boolean;
  now?: number;
}

export interface UndoStack {
  reset(value: string, start?: number, end?: number): void;
  record(value: string, start: number, end: number, opts?: UndoRecordOptions): void;
  undo(): UndoSnapshot | null;
  redo(): UndoSnapshot | null;
  current(): UndoSnapshot;
}

type EditKind = "insert" | "delete" | "other";

const MERGE_WINDOW_MS = 650;
const DEFAULT_MAX_ENTRIES = 100;

export function undoKey(event: {
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  key: string;
  isComposing?: boolean;
}): "undo" | "redo" | null {
  if (event.isComposing || !(event.ctrlKey || event.metaKey) || event.altKey) return null;
  const k = event.key.toLowerCase();
  if (k === "z" && !event.shiftKey) return "undo";
  if ((k === "z" && event.shiftKey) || (k === "y" && !event.shiftKey)) return "redo";
  return null;
}

function insertedWhitespace(prev: string, next: string, end: number): boolean {
  if (next.length !== prev.length + 1 || end <= 0 || end > next.length) return false;
  return /\s/.test(next[end - 1]);
}

/**
 * Lightweight, reliable Undo/Redo stack for `<textarea>` inputs.
 * WebKitGTK clears or drops native textarea undo history on programmatic
 * `value = ...` updates and across embedded child webviews; this stack keeps
 * Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y working consistently.
 */
export function createUndoStack(initial = "", maxEntries = DEFAULT_MAX_ENTRIES): UndoStack {
  let entries: UndoSnapshot[] = [{ value: initial, start: initial.length, end: initial.length }];
  let index = 0;
  let lastAt = 0;
  let lastKind: EditKind | null = null;

  return {
    reset(value, start = value.length, end = value.length) {
      entries = [{ value, start, end }];
      index = 0;
      lastAt = 0;
      lastKind = null;
    },

    record(value, start, end, opts) {
      const now = opts?.now ?? Date.now();
      const top = entries[index];
      if (value === top.value) {
        top.start = start;
        top.end = end;
        return;
      }

      // Discard redo tail after a new edit.
      if (index < entries.length - 1) {
        entries.length = index + 1;
      }

      const diff = value.length - top.value.length;
      const kind: EditKind = diff > 0 ? "insert" : diff < 0 ? "delete" : "other";
      const canMerge =
        !opts?.force &&
        index > 0 &&
        lastKind === kind &&
        Math.abs(diff) === 1 &&
        now - lastAt <= MERGE_WINDOW_MS &&
        !(kind === "insert" && insertedWhitespace(top.value, value, end));

      if (canMerge) {
        entries[index] = { value, start, end };
      } else {
        entries.push({ value, start, end });
        if (entries.length > maxEntries) {
          entries.shift();
        }
        index = entries.length - 1;
      }

      lastAt = now;
      lastKind = opts?.force ? null : kind;
    },

    undo() {
      if (index <= 0) return null;
      index -= 1;
      lastKind = null;
      return entries[index];
    },

    redo() {
      if (index >= entries.length - 1) return null;
      index += 1;
      lastKind = null;
      return entries[index];
    },

    current() {
      return entries[index];
    },
  };
}
