// Questions Muse asks with buttons, like Claude asks: a ```muse-ask block
// holding one to four questions with two to four options each. A single
// one-choice question sends on tap; otherwise the user picks and presses
// Send. "Something else" takes a typed answer. The answer goes back to Muse
// as the user's next message.
import { el } from "./markdown";

export type AskOption = { label: string; description?: string };
export type AskQuestion = { question: string; header?: string; options: AskOption[]; multi?: boolean };

/** The questions in a block, or null when it is not one Muse can ask. */
export function parseAsk(source: string): AskQuestion[] | null {
  let data: unknown;
  try {
    data = JSON.parse(source);
  } catch {
    return null;
  }
  const raw = Array.isArray(data) ? data : (data as { questions?: unknown })?.questions ?? [data];
  if (!Array.isArray(raw)) return null;
  const questions: AskQuestion[] = [];
  for (const q of raw.slice(0, 4)) {
    const item = q as Record<string, unknown>;
    const question = typeof item?.question === "string" ? item.question.trim() : "";
    const options = (Array.isArray(item?.options) ? item.options : [])
      .map((o: unknown) =>
        typeof o === "string"
          ? { label: o }
          : typeof (o as AskOption)?.label === "string"
            ? { label: (o as AskOption).label, description: typeof (o as AskOption).description === "string" ? (o as AskOption).description : undefined }
            : null,
      )
      .filter((o: AskOption | null): o is AskOption => !!o && !!o.label.trim())
      .slice(0, 6);
    if (!question || options.length < 1) continue;
    questions.push({ question, header: typeof item.header === "string" ? item.header : undefined, options, multi: item.multi === true });
  }
  return questions.length ? questions : null;
}

/** What the answer message says: one line per question. */
export function answerText(questions: AskQuestion[], picks: string[][]): string {
  if (questions.length === 1) return picks[0].join(", ");
  return questions.map((q, i) => `${q.header || q.question}: ${picks[i].join(", ") || "(no answer)"}`).join("\n");
}

/** The card. `answered` is the user's next message, when there is one: the
    card then shows what was chosen and takes no more input. */
export function askView(questions: AskQuestion[], answered: string | null, send: (text: string) => void): HTMLElement {
  const node = el("section", `question${answered !== null ? " answered" : ""}`);
  const picks: string[][] = questions.map(() => []);
  const others: HTMLInputElement[] = [];
  const quick = questions.length === 1 && !questions[0].multi;
  const submit = el("button", "q-send", "Send");
  submit.type = "button";
  const ready = () => questions.every((_, i) => picks[i].length > 0 || others[i]?.value.trim());
  const finish = () => {
    const all = questions.map((_, i) => {
      const typed = others[i]?.value.trim();
      return typed ? [...picks[i], typed] : picks[i];
    });
    node.classList.add("answered");
    node.querySelectorAll<HTMLButtonElement | HTMLInputElement>("button, input").forEach((b) => (b.disabled = true));
    send(answerText(questions, all));
  };
  questions.forEach((q, qi) => {
    const block = el("div", "q-block");
    if (q.header) block.append(el("span", "q-chip", q.header));
    block.append(el("p", "q-text", q.question));
    const list = el("div", "q-options");
    list.setAttribute("role", q.multi ? "group" : "radiogroup");
    q.options.forEach((option, oi) => {
      const row = el("button", "q-option");
      row.type = "button";
      row.setAttribute("role", q.multi ? "checkbox" : "radio");
      const chosen = answered !== null && answered.split(/[,\n]/).some((part) => part.replace(/^[^:]*:\s*/, "").trim() === option.label);
      row.setAttribute("aria-checked", String(chosen));
      row.append(el("span", "q-key", String(oi + 1)));
      const words = el("span", "q-words");
      words.append(el("b", "", option.label));
      if (option.description) words.append(el("small", "", option.description));
      row.append(words);
      row.addEventListener("click", (event) => {
        if (!event.isTrusted || node.classList.contains("answered")) return;
        if (q.multi) {
          const at = picks[qi].indexOf(option.label);
          if (at >= 0) picks[qi].splice(at, 1);
          else picks[qi].push(option.label);
          row.setAttribute("aria-checked", String(at < 0));
        } else {
          picks[qi] = [option.label];
          list.querySelectorAll(".q-option").forEach((b) => b.setAttribute("aria-checked", String(b === row)));
        }
        if (quick) return finish();
        submit.disabled = !ready();
      });
      list.append(row);
    });
    const other = el("input", "q-other");
    other.type = "text";
    other.placeholder = "Something else…";
    other.maxLength = 500;
    other.addEventListener("input", () => (submit.disabled = !ready()));
    other.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && !event.isComposing && ready()) {
        event.preventDefault();
        finish();
      }
    });
    others.push(other);
    list.append(other);
    block.append(list);
    node.append(block);
  });
  if (answered !== null) {
    node.querySelectorAll<HTMLButtonElement | HTMLInputElement>("button, input").forEach((b) => (b.disabled = true));
    node.append(el("p", "q-done", `Answered: ${answered.length > 140 ? `${answered.slice(0, 140)}…` : answered}`));
    return node;
  }
  submit.disabled = true;
  submit.addEventListener("click", (event) => event.isTrusted && finish());
  const foot = el("div", "q-foot");
  foot.append(el("span", "q-hint", quick ? "Tap an answer, or type your own" : "Pick your answers, then Send"), submit);
  node.append(foot);
  return node;
}
