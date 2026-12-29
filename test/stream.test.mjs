import test from "node:test";
import assert from "node:assert/strict";
import { streamMessages } from "../src/chat/stream.ts";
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
