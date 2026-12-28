import test from "node:test";
import assert from "node:assert/strict";
import { tasks, addTask, separateAnswers } from "../src/chat/taskTimeline.ts";

const msg = (at_ms, text, role = "user", reply_to = null) => ({
  at_ms, id: "m" + at_ms, role, text, reply_to, done: true, files: [], tool_result: null, push: false,
});
const step = (at_ms, title, state = "done") => ({ id: String(at_ms), at_ms, title, state, source: "app" });

test("one prompt can start three independent timelines and finish out of order", () => {
  const questions = msg(1, "Task 1: Read\nTask 2: Compare\nTask 3: Draft");
  const answer = msg(6, "### Task 3\nReady\n### Task 1\nRead it", "assistant");
  const list = tasks([questions, answer], [step(2, "Task 3: Draft"), step(3, "Task 2: Check", "running")], true);
  assert.equal(list.length, 3);
  assert.equal(list[0].reply.excerpt, "Read it");
  assert.equal(list[1].current, true);
  assert.equal(list[1].steps[0].id, "3");
  assert.equal(list[2].steps[0].id, "2");
  assert.equal(list[2].reply.excerpt, "Ready");
});

test("overlapping asks retain their replies and ambiguous steps are only shown once", () => {
  const list = tasks([msg(1, "Review"), msg(3, "Build"), msg(5, "Ready", "assistant", "m1"),
    msg(7, "Failed", "assistant", "m3")], [step(2, "Open"), step(4, "Read"), step(6, "Run", "failed")], false);
  assert.deepEqual(list.find(t => t.shared).steps.map(s => s.id), ["4"]);
  assert.equal(list.find(t => t.id === "m1").reply.excerpt, "Ready");
  assert.equal(list.find(t => t.id === "m3").steps[0].state, "failed");
  assert.equal(list.flatMap(t => t.steps).length, 3);
});

test("ignores tool results and pushes, preserves unlabelled answers as shared", () => {
  const list = tasks([msg(1, "1. Review\n2. Build"), { ...msg(2, "tool"), tool_result: "internal" },
    { ...msg(3, "Hi", "assistant"), push: true }, msg(4, "Finished", "assistant")], [], false);
  assert.equal(list.length, 3);
  assert.equal(list[0].shared, true);
  assert.equal(list[1].reply, undefined);
  assert.equal(list[2].reply, undefined);
});

test("leaves code, single requests and ordinary prose unchanged", () => {
  const code = "Example\n```txt\nTask 1: X\nTask 2: Y\n```";
  assert.equal(tasks([msg(1, code)], [], false).length, 1);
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

test("a draft answer and failed step cannot indicate completion", () => {
  const [task] = tasks([msg(1, "Inspect"), { ...msg(3, "Partial", "assistant"), done: false }], [step(2, "Read", "failed")], true);
  assert.equal(task.current, true);
  assert.equal(task.reply.done, false);
});


test("Muse's answer can separate a natural-language request and preserve earlier work", () => {
  const list = tasks([msg(1, "Read the report and check the build"), msg(5, "### Task 1\nRead\n### Task 2\nPassed", "assistant", "m1")],
    [step(2, "Task 2: Build"), step(3, "Read"), step(4, "Task 1: Review")], false);
  assert.deepEqual(list.map(t => t.steps.map(s => s.id)), [["3"], ["4"], ["2"]]);
  assert.equal(list[2].reply.excerpt, "Passed");
});

test("On it stays active when a second request receives a progress update", () => {
  const history = [msg(1, "Rename the repo"), msg(2, "On it, boss — renaming now.", "assistant"),
    msg(3, "How is the other job?"), { ...msg(4, "Here’s where it stands", "assistant"), done: false }];
  const list = tasks(history, [], true);
  assert.equal(list.length, 2);
  assert.ok(list.every(t => t.current && !t.reply.done));
  const result = tasks([...history, msg(5, "Renamed and verified.", "assistant", "m1")], [], true);
  assert.equal(result.find(t => t.id === "m1").current, false);
  assert.equal(result.find(t => t.id === "m3").current, true);
});

test("two running tools stay independent even after a short reply", () => {
  const list = tasks([msg(1, "Rename"), msg(2, "Checking now.", "assistant"), msg(4, "Build")],
    [step(3, "Rename", "running"), step(5, "Task 2: Build", "running")], true);
  assert.equal(list.length, 2);
  assert.ok(list.every(t => t.current && t.steps.length === 1));
});
