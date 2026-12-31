import assert from "node:assert/strict";
import test from "node:test";
import { createUndoStack, undoKey } from "../src/undoStack.ts";

test("undo restores text deleted via Ctrl+A Backspace or repeated Backspace", () => {
  const stack = createUndoStack("");
  let t = 1000;
  // Type "hello"
  for (const [i, ch] of [..."hello"].entries()) {
    const prev = stack.current().value;
    stack.record(prev + ch, i + 1, i + 1, { now: t });
    t += 50;
  }
  assert.equal(stack.current().value, "hello");

  // Select all and delete everything at once.
  stack.record("", 0, 0, { now: t + 100 });
  assert.equal(stack.current().value, "");

  // Ctrl+Z brings "hello" right back with caret restored.
  const restored = stack.undo();
  assert.deepEqual(restored, { value: "hello", start: 5, end: 5 });

  // Redo removes it again.
  assert.deepEqual(stack.redo(), { value: "", start: 0, end: 0 });
});

test("switching from typing to backspace creates a clean undo step", () => {
  const stack = createUndoStack("");
  let t = 1000;
  for (const [i, ch] of [..."muse"].entries()) {
    stack.record(stack.current().value + ch, i + 1, i + 1, { now: t });
    t += 40;
  }
  // Delete 3 chars quickly with Backspace.
  stack.record("mus", 3, 3, { now: t + 40 });
  stack.record("mu", 2, 2, { now: t + 80 });
  stack.record("m", 1, 1, { now: t + 120 });

  assert.equal(stack.undo()?.value, "muse");
  assert.equal(stack.undo()?.value, "");
  assert.equal(stack.undo(), null);
});

test("whitespace and forced programmatic edits create clean word-level undo boundaries", () => {
  const stack = createUndoStack("");
  let t = 100;
  for (const ch of "hi there") {
    const next = stack.current().value + ch;
    stack.record(next, next.length, next.length, { now: t });
    t += 50;
  }
  assert.equal(stack.current().value, "hi there");

  stack.record("Task 1: hi there\nTask 2: ", 25, 25, { force: true, now: t + 50 });

  assert.equal(stack.undo()?.value, "hi there");
  assert.equal(stack.undo()?.value, "hi");
  assert.equal(stack.undo()?.value, "");
  assert.equal(stack.undo(), null);
});

test("reset clears history and respects maxEntries cap", () => {
  const stack = createUndoStack("", 3);
  stack.record("a", 1, 1, { force: true, now: 1 });
  stack.record("ab", 2, 2, { force: true, now: 2 });
  stack.record("abc", 3, 3, { force: true, now: 3 });
  assert.equal(stack.undo()?.value, "ab");
  assert.equal(stack.undo()?.value, "a");
  assert.equal(stack.undo(), null);

  stack.reset("saved draft");
  assert.equal(stack.current().value, "saved draft");
  assert.equal(stack.undo(), null);
});

test("undoKey recognizes Ctrl+Z, Cmd+Z, Ctrl+Shift+Z, and Ctrl+Y", () => {
  assert.equal(undoKey({ ctrlKey: true, metaKey: false, altKey: false, shiftKey: false, key: "z" }), "undo");
  assert.equal(undoKey({ ctrlKey: false, metaKey: true, altKey: false, shiftKey: false, key: "Z" }), "undo");
  assert.equal(undoKey({ ctrlKey: true, metaKey: false, altKey: false, shiftKey: true, key: "Z" }), "redo");
  assert.equal(undoKey({ ctrlKey: true, metaKey: false, altKey: false, shiftKey: false, key: "y" }), "redo");
  assert.equal(undoKey({ ctrlKey: true, metaKey: false, altKey: true, shiftKey: false, key: "z" }), null);
  assert.equal(undoKey({ ctrlKey: true, metaKey: false, altKey: false, shiftKey: false, key: "z", isComposing: true }), null);
});
