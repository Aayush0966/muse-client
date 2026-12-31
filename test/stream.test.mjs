import test from "node:test";
import assert from "node:assert/strict";
import { streamMessages, textDelta } from "../src/chat/stream.ts";
import { imageCaption } from "../src/chat/checklist.ts";

const complete = { seq: 1, id: "one", done: true, text: "Hello" };
const draft = { seq: 2, id: "draft", done: false, text: "Hel" };
const base = { session: "main", messages: [complete, draft] };
const frame = { session: "main", prefix: [1, 1, "one"], messages: [{ ...draft, text: "Hello" }] };

test("stream replaces overlapping drafts without reparsing completed messages", () => {
  const another = { ...draft, seq: 3, id: "second" };
  const messages = streamMessages(base, { ...frame, messages: [...frame.messages, another] });
  assert.equal(messages[0], complete);
  assert.deepEqual(messages.slice(1), [...frame.messages, another]);
  const next = streamMessages({ ...base, messages }, frame);
  assert.deepEqual(next, [complete, ...frame.messages]);
  assert.equal(streamMessages(null, base), base.messages);
  assert.equal(streamMessages(base, { ...base, messages: [] }).length, 0);
});

test("a stale stream cannot replace a different tab or unconfirmed history", () => {
  assert.equal(streamMessages(null, frame), null);
  assert.equal(streamMessages({ ...base, session: null }, frame), null);
  for (const prefix of [[2, 2, "draft"], [8, 1, "one"], [1, 3, "one"], [1, 1, "old"]]) {
    assert.equal(streamMessages(base, { ...frame, prefix }), null);
  }
});

test("only authored captions are shown below inline images", () => {
  const filename = "ga-child-tool-40b60abc-cbd9-42ce-b2ea-e605af793be3-call_01a2c191ba417453b60371fe2808cee2.jpg";
  const src = "sandbox://screens/" + filename;
  for (const alt of ["", src, filename, "https://example.com/preview.jpg", "data:image/png;base64,aaaa"]) {
    assert.equal(imageCaption(alt, src, filename), "");
  }
  assert.equal(imageCaption("  Release page  ", src, filename), "Release page");
});

test("the incremental path requires one unfinished text reply and the same completed history", () => {
  const message = {
    ...draft, at_ms: 10, role: "assistant", files: [], choices: [], voices: [],
    html: null, card: null, tool_result: null, reply_to: null,
  };
  const older = [complete, message];
  const delta = { ...message, text: "Hello with **bold**" };
  const next = [complete, delta];
  assert.ok(textDelta(older, next, frame.prefix));
  assert.equal(textDelta(older, next), false);
  assert.equal(textDelta(older, [{ ...complete }, delta], frame.prefix), false);
  assert.equal(textDelta(older, [...next, draft], frame.prefix), false);
  for (const change of [
    { done: true }, { role: "user" }, { id: "other" }, { seq: 5 }, { at_ms: 20 },
    { files: [{}] }, { choices: [{}] }, { voices: ["voice"] }, { html: "<p>" },
    { card: {} }, { tool_result: "" }, { reply_to: "one" }, { text: "![a](test)" },
    { text: "```html" }, { text: "~~~js" }, { text: "" },
  ]) {
    const rich = [complete, { ...delta, ...change }];
    assert.equal(textDelta(older, rich, frame.prefix), false);
    assert.equal(textDelta(rich, next, frame.prefix), false);
  }
});
