import test from "node:test";
import assert from "node:assert/strict";
import { conversations, filterConversations, PAGE_SIZE } from "../src/chat/conversations.ts";

const sessions = [
  { id: "1", title: "Meeting · Progress", unread: 2 },
  { id: "2", title: "Paper prototype", unread: 0, working: true, has_unread: true },
  { id: "3", title: "Workflow: Release", unread: 0 },
  { id: "4", title: "Asked by June", unread: 0 },
];
const tabs = [
  { session: "temp", temporary: true, title: "Private title", working: false, unread: false, active: false },
  { session: "2", title: "Paper prototype", working: false, unread: false, active: true },
  { session: null, title: "Main chat", working: true, unread: false, active: false },
];
const items = conversations(sessions, tabs, "2");
const projects = new Map([["1", "Client work"], ["2", "Client work"]]);

test("main is pinned, tabs are unique and live status wins over history", () => {
  assert.deepEqual(items.map(i => i.id), ["", "temp", "2", "1", "3", "4"]);
  assert.equal(items[0].phase, "working");
  assert.equal(items[1].title, "Temporary chat");
  assert.equal(items[2].active, true);
  assert.equal(items[2].unread, false);
  assert.equal(items[2].phase, "idle");
  assert.equal(items[3].unread, true);
  assert.equal(conversations([], [], "missing")[1].active, true);
});

test("project and category counts exclude hidden rows and temporary chats cannot be selected", () => {
  const result = filterConversations(items, "all", "", true, projects, "");
  assert.deepEqual(result.matches.map(i => i.id), ["2", "1", "3", "4"]);
  assert.equal(result.counts.all, 4);
  assert.equal(result.counts.asked, 1);
  const scoped = filterConversations(items, "workflows", "", false, projects, "Client work");
  assert.equal(scoped.active, "all");
  assert.equal(scoped.counts.all, 2);
  assert.equal(scoped.counts.meetings, 1);
  assert.equal(filterConversations(items, "meetings", "CLIENT", false, projects, "").matches[0].id, "1");
});

test("search covers history beyond the first page, including category names", () => {
  const many = conversations(Array.from({ length: PAGE_SIZE * 5 }, (_, i) => ({
    id: String(i), title: i === PAGE_SIZE * 4 ? "Pill · Needle" : "Other", unread: null,
  })), [], null);
  for (const query of [" Needle ", "Pill"]) {
    const { matches } = filterConversations(many, "all", query, false, new Map(), "");
    assert.deepEqual(matches.map(m => m.id), [String(PAGE_SIZE * 4)]);
  }
});
