import test from "node:test";
import assert from "node:assert/strict";
import { tasks, addTask, separateAnswers } from "../src/chat/taskTimeline.ts";

const msg = (at_ms, text, role = "user", reply_to = null) => ({
  at_ms, id: "m" + at_ms, role, text, reply_to, done: true, files: [], tool_result: null, push: false,
});
const step = (at_ms, title, state = "done") => ({ id: String(at_ms), at_ms, title, state, source: "app" });

const report = (at, task_updates, text = "") => ({ ...msg(at, text, "assistant"), task_updates });
const task = (id, title, state, note = "", progress) => ({ id, title, state, note, progress });
const find = (list, n) => list.find(t => t.title.startsWith(n + ". "));

test("only Muse creates tasks, never lists, reply text, user metadata or tool activity", () => {
  const fake = { ...msg(1, "Task 1: A\\nTask 2: B"), task_updates: [task(1, "Fake", "working")] };
  assert.deepEqual(tasks([fake, msg(2, "### Task 1\\nFinished", "assistant")], []), []);
  const other = tasks([msg(1, "Build")], [step(2, "Task 1: Inspect", "running")]);
  assert.equal(other.length, 1);
  assert.equal(other[0].state, "unassigned");
});

test("three independent tasks complete out of order, never by tool completion", () => {
  const start = report(1, [task(1, "Read", "working"), task(2, "Compare", "working"), task(3, "Draft", "queued")]);
  const finish = report(5, [task(3, "Draft", "done", "Sent"), task(1, "Read", "done", "Verified")],
    "### Task 3\\nSent\\n### Task 1\\nVerified");
  const list = tasks([start, finish], [step(2, "Task 3: Draft"), { ...step(3, "Read"), muse_task: 2 }]);
  assert.equal(list.length, 3);
  assert.equal(list[0].state, "working");
  assert.equal(find(list, 1).state, "done");
  assert.equal(find(list, 2).steps[0].id, "3");
  assert.equal(find(list, 3).steps[0].id, "2");
  assert.equal(find(list, 3).state, "done");
});

test("an acknowledgement then a second request cannot finish the rename", () => {
  const history = [msg(1, "Rename the repo"), report(2, [task(11, "Rename", "working", "Checking redirects", 45)], "On it, boss."),
    msg(3, "How is the other job?"), report(4, [task(12, "Streetahari", "working", "Checking the build")]),
    msg(5, "All done.", "assistant", "m1")];
  const list = tasks(history, []);
  assert.equal(list.length, 2);
  assert.ok(list.every(t => t.state === "working"));
  assert.equal(find(list, 11).progress, 45);
  assert.equal(find(list, 12).progress, undefined);
  const result = tasks([...history, report(6, [task(11, "Rename", "done", "Redirect verified", 100)])], []);
  assert.equal(find(result, 11).state, "done");
  assert.equal(find(result, 11).reports.length, 2);
  assert.equal(find(result, 12).state, "working");
});

test("unassigned steps are shown once and never move between overlapping jobs", () => {
  const history = [report(1, [task(42, "Build", "working"), task(7, "Review", "done")])];
  const list = tasks(history, [step(2, "Open"), step(3, "Task 7: Read"), step(4, "Task 2: Test")]);
  assert.deepEqual(list.find(t => t.state === "unassigned").steps.map(s => s.id), ["2", "4"]);
  assert.deepEqual(find(list, 7).steps.map(s => s.id), ["3"]);
  assert.equal(find(list, 42).steps.length, 0);
});

test("explicit reports survive replay and use separate keys for each chat", () => {
  const update = report(1, [task(1, "Login", "blocked", "Sign in"), task(2, "Clone", "failed"), task(3, "Build", "cancelled")]);
  const a = tasks([update, update], [], "a");
  const b = tasks([update], [], "b");
  assert.equal(a.length, 3);
  assert.equal(find(a, 1).reports.length, 1);
  assert.equal(find(a, 1).state, "blocked");
  assert.equal(find(a, 2).state, "failed");
  assert.equal(find(a, 3).state, "cancelled");
  assert.notEqual(find(a, 1).id, find(b, 1).id);
});

test("leaves code, single requests and ordinary prose unchanged", () => {
  const code = "Example\n```txt\nTask 1: X\nTask 2: Y\n```";
  assert.equal(tasks([msg(1, code)], []).length, 0);
  assert.equal(separateAnswers(code), code);
  assert.equal(separateAnswers("Task 1: X\nTask 2: Y"), "Task 1: X\n\nTask 2: Y");
  assert.equal(separateAnswers("First and second"), "First and second");
});

test("task button preserves drafts and supports adding to an existing list", () => {
  assert.equal(addTask("Draft"), "Task 1: Draft\nTask 2: ");
  assert.equal(addTask("Task 1: Draft\nTask 2: Check"), "Task 1: Draft\nTask 2: Check\nTask 3: ");
  assert.equal(addTask("Task 1: "), "Task 1: ");
  assert.equal(addTask("- first\n- second"), "- first\n- second\n- ");
});

test("newest updates first within active and completed tasks, including overlapping steps", () => {
  const history = [
    report(10, [task(1, "Task 1: Build", "working", "Task 1: Task 1: Starting")]),
    report(20, [task(2, "Deploy", "working")]),
    report(30, [task(3, "Review", "done")]),
    report(40, [task(4, "Check", "done")]),
  ];
  assert.deepEqual(tasks(history, []).map(t => t.updatedAt), [20, 10, 40, 30]);
  const action = step(50, "Task 1: Task 1: Read page", "running");
  const list = tasks(history, [action]);
  assert.equal(list[0].title, "1. Build");
  assert.equal(list[0].steps[0].title, "Read page");
  assert.equal(list[0].reports[0].text, "Starting");
  assert.equal(action.title, "Task 1: Task 1: Read page");
  assert.equal(list[0].updatedAt, 50);
  assert.equal(list[0].state, "working");
});
