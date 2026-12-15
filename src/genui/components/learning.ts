// Learning: quizzes with feedback and a score, flashcards with spaced review,
// fill-in-the-blank, and stepwise lessons. Answers stay in the widget state,
// so a quiz keeps its place after a reload and Muse is never asked to grade.
import "../styles/base.css";
import "../styles/learning.css";
import { define } from "../core/registry";
import { arr, bool, str } from "../core/schemas";
import { button, clamp, h } from "../render/dom";
import { bound, inlineMd } from "./shared";

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const norm = (v: unknown) => String(v ?? "").trim().toLowerCase().replace(/\s+/g, " ");
const shuffled = <T,>(list: T[], seed: number): T[] => {
  const a = list.slice();
  let x = seed || 1;
  for (let i = a.length - 1; i > 0; i--) {
    x = (x * 1664525 + 1013904223) >>> 0;
    const j = x % (i + 1);
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
};

type Q = { q: string; options: string[]; answer: number[]; why: string; multi: boolean };
function questions(raw: unknown[]): Q[] {
  return raw.filter(isObj).slice(0, 40).map((o) => {
    const options = (Array.isArray(o.options) ? o.options : []).slice(0, 8).map(String);
    const a = o.answer ?? o.correct;
    const list = (Array.isArray(a) ? a : [a]).map((x) => (typeof x === "number" ? x : options.findIndex((op) => norm(op) === norm(x)))).filter((n) => n >= 0 && n < options.length);
    return { q: String(o.q ?? o.question ?? ""), options, answer: list, why: String(o.why ?? o.explanation ?? ""), multi: list.length > 1 };
  }).filter((q) => q.q && q.options.length > 1 && q.answer.length);
}

export const defs = [
  define({
    type: "quiz",
    binds: true,
    events: ["finish"],
    props: { questions: arr(), practice: bool(false), title: str("", 160), retry: bool(true) },
    example: { type: "quiz", questions: [{ q: "Which is O(log n)?", options: ["Linear search", "Binary search", "Bubble sort"], answer: 1, why: "It halves the range every step." }] },
    render(ctx) {
      ctx.el.classList.add("gu-quiz");
      type S = { at: number; picks: Record<string, number[]>; shown: Record<string, boolean>; done?: boolean };
      const st = bound<S>(ctx, { at: 0, picks: {}, shown: {} });
      const box = h("div", "gu-quiz-box", undefined, { "aria-live": "polite" });
      ctx.el.append(box);
      const save = (n: Partial<S>) => ctx.set(ctx.key, { ...st(), ...n });
      ctx.effect(() => {
        const qs = questions(ctx.p("questions"));
        const s = st();
        box.replaceChildren();
        if (!qs.length) return void box.append(h("p", "gu-hint", "No questions."));
        const practice = ctx.p<boolean>("practice");
        const right = (i: number) => {
          const p = s.picks[i] ?? [];
          return p.length === qs[i].answer.length && qs[i].answer.every((a) => p.includes(a));
        };
        if (s.done) {
          const score = qs.filter((_, i) => right(i)).length;
          box.append(h("div", "gu-score", `${score} / ${qs.length}`), h("p", "gu-hint", score === qs.length ? "All correct." : `${qs.length - score} to review.`));
          const wrong = qs.map((q, i) => ({ q, i })).filter(({ i }) => !right(i));
          for (const { q } of wrong.slice(0, 10)) {
            const row = h("div", "gu-review");
            row.append(h("b", "", q.q), h("span", "gu-hint", `Answer: ${q.answer.map((a) => q.options[a]).join(", ")}`));
            if (q.why) row.append(h("span", "gu-why", q.why));
            box.append(row);
          }
          if (ctx.p<boolean>("retry")) box.append(button("Try again", "gu-btn", () => ctx.set(ctx.key, { at: 0, picks: {}, shown: {} }), { "data-kind": "primary" }));
          return;
        }
        const i = clamp(s.at, 0, qs.length - 1);
        const q = qs[i];
        const picks = s.picks[i] ?? [];
        const checked = s.shown[i] === true;
        const head = h("div", "gu-quiz-head");
        head.append(h("span", "gu-hint", `Question ${i + 1} of ${qs.length}`));
        const bar = h("div", "gu-qbar");
        const fill = h("span");
        fill.style.width = `${(i / qs.length) * 100}%`;
        bar.append(fill);
        box.append(head, bar, h("h4", "gu-q", q.q));
        if (q.multi) box.append(h("p", "gu-hint", "Choose all that apply."));
        const list = h("div", "gu-opts", undefined, { role: q.multi ? "group" : "radiogroup" });
        q.options.forEach((o, k) => {
          const on = picks.includes(k);
          const cls = checked ? (q.answer.includes(k) ? " is-right" : on ? " is-wrong" : "") : on ? " is-on" : "";
          const b = button("", `gu-opt${cls}`, () => {
            if (checked) return;
            const next = q.multi ? (on ? picks.filter((x) => x !== k) : [...picks, k]) : [k];
            const upd = { picks: { ...s.picks, [i]: next } };
            // Practice mode marks a single-choice answer at once.
            save(practice && !q.multi ? { ...upd, shown: { ...s.shown, [i]: true } } : upd);
          }, { role: q.multi ? "checkbox" : "radio", "aria-checked": String(on) });
          b.append(h("span", "gu-opt-mark", String.fromCharCode(65 + k)), h("span", "", o));
          list.append(b);
        });
        box.append(list);
        if (checked) {
          const ok = right(i);
          box.append(h("p", `gu-verdict ${ok ? "gu-ok" : "gu-bad"}`, ok ? "Correct." : "Not quite."));
          if (q.why) box.append(h("p", "gu-why", q.why));
        }
        const row = h("div", "gu-panel-row");
        if (i > 0) row.append(button("Back", "gu-btn", () => save({ at: i - 1 }), { "data-kind": "quiet" }));
        if (!checked) row.append(button("Check", "gu-btn", () => save({ shown: { ...s.shown, [i]: true } }), { "data-kind": "primary", disabled: picks.length ? undefined : "" }));
        else row.append(button(i === qs.length - 1 ? "Finish" : "Next", "gu-btn", () => {
          if (i === qs.length - 1) {
            save({ done: true });
            ctx.emit("finish", { score: qs.filter((_, n) => right(n)).length, total: qs.length });
          } else save({ at: i + 1 });
        }, { "data-kind": "primary" }));
        box.append(row);
      });
    },
  }),
  define({
    type: "flashcards",
    binds: true,
    props: { cards: arr(), shuffle: bool(false), title: str("", 160) },
    example: { type: "flashcards", cards: [{ front: "HTTP 404", back: "Not found" }, { front: "HTTP 301", back: "Moved permanently" }] },
    render(ctx) {
      ctx.el.classList.add("gu-cards");
      // Each card is "again" (shown soon) or "known" (shown last), Leitner style.
      type S = { order: number[]; known: number[]; at: number; flipped: boolean; round: number };
      const st = bound<S>(ctx, { order: [], known: [], at: 0, flipped: false, round: 0 });
      const wrap = h("div", "gu-cards-box");
      ctx.el.append(wrap);
      const cards = () => ctx.p<unknown[]>("cards").filter(isObj).slice(0, 100).map((c) => ({ front: String(c.front ?? c.q ?? ""), back: String(c.back ?? c.a ?? "") }));
      const put = (n: Partial<S>) => ctx.set(ctx.key, { ...st(), ...n });
      const start = (known: number[], round: number) => {
        const all = cards().map((_, i) => i).filter((i) => !known.includes(i));
        put({ order: ctx.p<boolean>("shuffle") ? shuffled(all, round + 7) : all, known, at: 0, flipped: false, round });
      };
      ctx.effect(() => {
        const list = cards();
        const s = st();
        if (!list.length) return wrap.replaceChildren(h("p", "gu-hint", "No cards."));
        if (!s.order.length && s.known.length < list.length && s.round === 0) return queueMicrotask(() => start([], 1));
        wrap.replaceChildren();
        if (s.at >= s.order.length) {
          wrap.append(h("div", "gu-score", `${s.known.length} / ${list.length}`), h("p", "gu-hint", s.known.length === list.length ? "You know them all." : "Round finished."));
          const row = h("div", "gu-panel-row");
          if (s.known.length < list.length) row.append(button("Review the rest", "gu-btn", () => start(s.known, s.round + 1), { "data-kind": "primary" }));
          row.append(button("Start over", "gu-btn", () => start([], s.round + 1), { "data-kind": "quiet" }));
          return wrap.append(row);
        }
        const c = list[s.order[s.at]];
        const card = button("", `gu-flip${s.flipped ? " is-flipped" : ""}`, () => put({ flipped: !s.flipped }), { "aria-label": s.flipped ? `Back: ${c.back}. Flip to front.` : `Front: ${c.front}. Flip to back.` });
        const side = (cls: string, text: string) => {
          const f = h("span", `gu-face ${cls}`);
          f.append(inlineMd(text, (u) => ctx.host.open(u)));
          return f;
        };
        card.append(side("gu-front", c.front), side("gu-back", c.back));
        wrap.append(h("div", "gu-hint", `Card ${s.at + 1} of ${s.order.length}`), card);
        const row = h("div", "gu-panel-row");
        if (s.flipped) {
          row.append(
            button("Again", "gu-btn", () => put({ order: [...s.order, s.order[s.at]], at: s.at + 1, flipped: false }), { "data-kind": "quiet" }),
            button("Got it", "gu-btn", () => put({ known: [...s.known, s.order[s.at]], at: s.at + 1, flipped: false }), { "data-kind": "primary" }),
          );
        } else row.append(button("Show answer", "gu-btn", () => put({ flipped: true }), { "data-kind": "primary" }));
        wrap.append(row);
      });
    },
  }),
  define({
    type: "fill",
    binds: true,
    events: ["finish"],
    props: { text: str("", 4000), blanks: arr(), title: str("", 160), hints: bool(true) },
    example: { type: "fill", text: "The ___ keyword declares a constant, and ___ declares a variable.", blanks: ["const", "let"] },
    render(ctx) {
      ctx.el.classList.add("gu-fill");
      type S = { vals: string[]; checked: boolean };
      const st = bound<S>(ctx, { vals: [], checked: false });
      const box = h("div", "gu-fill-box");
      const row = h("div", "gu-panel-row");
      const msg = h("p", "gu-verdict");
      ctx.el.append(box, msg, row);
      let inputs: HTMLInputElement[] = [];
      ctx.effect(() => {
        const answers = ctx.p<unknown[]>("blanks").slice(0, 20).map((a) => (Array.isArray(a) ? a.map(String) : [String(a)]));
        const s = st();
        const parts = ctx.p<string>("text").split("___");
        box.replaceChildren();
        inputs = [];
        parts.forEach((t, i) => {
          box.append(t);
          if (i >= parts.length - 1 || i >= answers.length) return;
          const input = h("input", "gu-blank", undefined, { type: "text", "aria-label": `Blank ${i + 1}`, autocomplete: "off", spellcheck: "false" });
          input.value = s.vals[i] ?? "";
          input.size = Math.max(5, Math.min(24, Math.max(...answers[i].map((a) => a.length)) + 2));
          const ok = answers[i].some((a) => norm(a) === norm(input.value));
          if (s.checked) input.classList.add(ok ? "is-right" : "is-wrong");
          input.addEventListener("input", () => {
            const vals = [...inputs.map((n) => n.value)];
            ctx.set(ctx.key, { vals, checked: false });
          });
          input.addEventListener("keydown", (e) => e.key === "Enter" && check());
          inputs.push(input);
          box.append(input);
        });
        const right = answers.filter((a, i) => a.some((x) => norm(x) === norm(s.vals[i]))).length;
        msg.textContent = s.checked ? (right === answers.length ? "All correct." : `${right} of ${answers.length} correct.`) : "";
        msg.className = `gu-verdict ${s.checked ? (right === answers.length ? "gu-ok" : "gu-bad") : ""}`;
        row.replaceChildren(button("Check", "gu-btn", check, { "data-kind": "primary" }));
        if (s.checked && right < answers.length && ctx.p<boolean>("hints")) {
          row.append(button("Show answers", "gu-btn", () => ctx.set(ctx.key, { vals: answers.map((a) => a[0]), checked: true }), { "data-kind": "quiet" }));
        }
        row.append(button("Clear", "gu-btn", () => ctx.set(ctx.key, { vals: [], checked: false }), { "data-kind": "quiet" }));
      });
      function check() {
        ctx.set(ctx.key, { vals: inputs.map((n) => n.value), checked: true });
        ctx.emit("finish");
      }
    },
  }),
  define({
    type: "lesson",
    binds: true,
    props: { sections: arr(), title: str("", 160) },
    example: { type: "lesson", sections: [{ title: "Idea", text: "A **closure** keeps variables from where it was made." }, { title: "Check", check: { q: "Does a closure copy the variable?", options: ["Yes", "No, it keeps the same one"], answer: 1 } }] },
    render(ctx) {
      ctx.el.classList.add("gu-lesson");
      type S = { at: number; passed: Record<string, boolean> };
      const st = bound<S>(ctx, { at: 0, passed: {} });
      const box = h("div", "gu-lesson-box");
      ctx.el.append(box);
      ctx.effect(() => {
        const secs = ctx.p<Record<string, unknown>[]>("sections").filter(isObj).slice(0, 20);
        const s = st();
        const i = clamp(s.at, 0, Math.max(0, secs.length - 1));
        const sec = secs[i];
        box.replaceChildren();
        if (!sec) return;
        const nav = h("div", "gu-step-dots");
        secs.forEach((_, k) => nav.append(button(String(k + 1), `gu-step-dot${k === i ? " is-on" : k < i || s.passed[k] ? " is-done" : ""}`, () => ctx.set(ctx.key, { ...s, at: k }), { "aria-label": `Section ${k + 1}`, "aria-current": String(k === i) })));
        const body = h("div", "gu-lesson-body");
        if (sec.title) body.append(h("h4", "gu-q", String(sec.title)));
        if (sec.text) {
          const p = h("div", "gu-md");
          p.append(inlineMd(String(sec.text), (u) => ctx.host.open(u)));
          body.append(p);
        }
        if (sec.code) body.append(h("pre", "gu-pre", String(sec.code).slice(0, 4000)));
        let blocked = false;
        const check = sec.check;
        if (isObj(check)) {
          const qs = questions([check]);
          if (qs[0]) {
            const q = qs[0];
            const done = s.passed[i] === true;
            blocked = !done;
            body.append(h("p", "gu-q-small", q.q));
            const opts = h("div", "gu-opts");
            const msg = h("p", "gu-verdict");
            q.options.forEach((o, k) => opts.append(button(o, `gu-opt${done && q.answer.includes(k) ? " is-right" : ""}`, () => {
              if (q.answer.includes(k)) ctx.set(ctx.key, { ...s, passed: { ...s.passed, [i]: true } });
              else {
                msg.textContent = "Not yet. Try another.";
                msg.className = "gu-verdict gu-bad";
              }
            })));
            body.append(opts, msg);
            if (done && q.why) body.append(h("p", "gu-why", q.why));
          }
        }
        const row = h("div", "gu-panel-row");
        if (i > 0) row.append(button("Back", "gu-btn", () => ctx.set(ctx.key, { ...s, at: i - 1 }), { "data-kind": "quiet" }));
        if (i < secs.length - 1) row.append(button("Next", "gu-btn", () => ctx.set(ctx.key, { ...s, at: i + 1 }), { "data-kind": "primary", disabled: blocked ? "" : undefined }));
        box.append(nav, body, row);
        const total = secs.filter((x) => isObj(x.check)).length;
        if (total) box.append(h("p", "gu-hint", `${Object.keys(s.passed).length} of ${total} checks passed`));
      });
    },
  }),
];
