// Quick ask (src-tauri/src/quick.rs): one question to either Muse from
// anywhere. Pick a Muse, type, Enter. The question goes to that Muse's open
// chat, so the conversation carries on there; the answer shows here.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import "@fontsource-variable/figtree";
import "@fontsource-variable/newsreader";
import { el, markdown } from "../chat/markdown";
import { hueFor, loadAccounts } from "../storage";
import { initTheme } from "../theme";
import "./quick.css";

initTheme();

type Muse = { id: string; label: string; name: string | null; phase: string; activity: string | null };
type Reply = { answer: string; done: boolean };

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const box = $<HTMLTextAreaElement>("q");
const askButton = $<HTMLButtonElement>("ask");
const status = $("status");
const answer = $("answer");
const KEY = "muse-client.quick.account";

let muses: Muse[] = [];
let chosen = localStorage.getItem(KEY) ?? "";
/** The question waiting for an answer, if any. */
let waiting: { account: string; since: number } | null = null;
let asked: string | null = null;

const nameOf = (m: Muse) => m.name || m.label;
const current = () => muses.find((m) => m.id === chosen) ?? muses[0];

function drawMuses() {
  const order = loadAccounts();
  const holder = $("muses");
  holder.replaceChildren(
    ...muses.map((muse) => {
      const chip = el("button", "muse");
      chip.type = "button";
      chip.setAttribute("role", "radio");
      chip.setAttribute("aria-checked", String(muse.id === current()?.id));
      chip.style.setProperty("--hue", hueFor(order, muse.id));
      chip.append(el("span", "mark", nameOf(muse).charAt(0).toUpperCase()), el("span", "", nameOf(muse)));
      if (muse.phase === "working") chip.append(el("span", "busy-dot"));
      chip.title = muse.phase === "working" ? `${nameOf(muse)} is working${muse.activity ? `: ${muse.activity}` : ""}` : nameOf(muse);
      chip.addEventListener("click", () => pick(muse.id));
      return chip;
    }),
  );
  const muse = current();
  document.documentElement.style.setProperty("--hue", muse ? hueFor(order, muse.id) : "");
  box.placeholder = muse ? `Ask ${nameOf(muse)} anything` : "Sign in to a Muse in the app first";
  paint();
}

function pick(id: string) {
  chosen = id;
  localStorage.setItem(KEY, id);
  drawMuses();
  box.focus();
}

function paint() {
  askButton.disabled = !box.value.trim() || !current() || waiting !== null;
  $("open").hidden = asked === null;
}

async function load() {
  try {
    muses = await invoke<Muse[]>("quick_accounts");
  } catch (e) {
    status.textContent = String(e);
    muses = [];
  }
  drawMuses();
}

function grow() {
  box.style.height = "auto";
  box.style.height = `${Math.min(box.scrollHeight, 160)}px`;
}

async function ask() {
  const muse = current();
  const text = box.value.trim();
  if (!muse || !text || waiting) return;
  waiting = { account: muse.id, since: Date.now() };
  asked = muse.id;
  answer.hidden = false;
  answer.replaceChildren(el("p", "asked", text), el("p", "thinking", `${nameOf(muse)} is on it…`));
  box.value = "";
  grow();
  paint();
  status.textContent = "";
  const poll = setInterval(() => void watch(muse), 1000);
  try {
    const reply = await invoke<Reply>("quick_ask", { account: muse.id, text });
    const body = el("div", "body");
    body.append(markdown(reply.answer || "(no text in the reply)", (url) => void (/^https?:/i.test(url) ? openUrl(url) : invoke("quick_open", { account: muse.id })).catch(() => {})));
    answer.replaceChildren(el("p", "asked", text), body);
    status.textContent = reply.done ? `${nameOf(muse)} answered` : `${nameOf(muse)} is still working; the rest will be in the chat`;
  } catch (e) {
    answer.replaceChildren(el("p", "asked", text), el("p", "failed", String(e)));
    status.textContent = "";
  } finally {
    clearInterval(poll);
    waiting = null;
    paint();
    box.focus();
  }
}

/** While waiting: what the Muse is doing, in a few words. */
async function watch(muse: Muse) {
  if (!waiting) return;
  try {
    const now = await invoke<{ phase: string; activity: string | null }>("quick_status", { account: muse.id });
    const line = answer.querySelector(".thinking");
    if (line && now.activity) line.textContent = `${now.activity.replace(/[.…]+$/, "")}…`;
  } catch {
    // The next tick tries again.
  }
}

box.addEventListener("input", () => {
  grow();
  paint();
});
box.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    void ask();
  } else if (event.key === "Tab" && muses.length > 1) {
    event.preventDefault();
    const at = muses.findIndex((m) => m.id === current()?.id);
    pick(muses[(at + (event.shiftKey ? muses.length - 1 : 1)) % muses.length].id);
  }
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") void invoke("quick_hide").catch(() => {});
});
askButton.addEventListener("click", () => void ask());
$("open").addEventListener("click", () => {
  if (asked) void invoke("quick_open", { account: asked }).catch((e) => (status.textContent = String(e)));
});
void listen("quick://shown", () => {
  void load();
  box.focus();
  box.select();
});
void load().then(() => box.focus());
