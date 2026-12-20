// A question one Muse asked the other (the ask_muse tool), shown in the
// asking chat as a card: what was asked, and the other Muse's answer. The
// answer used to be buried in a folded tool step.
import { el, markdown } from "./markdown";
import { span, type Step } from "./steps";

export const isAsk = (step: Step) => step.source === "app" && step.name === "ask_muse";

/** "Bona answered:\n\n…" → ["Bona", "…"]. */
export function parseAnswer(output: string): { who: string | null; answer: string } {
  const found = /^(.{1,60}?) answered:\s*\n\n?([\s\S]*)$/.exec(output.trim());
  return found ? { who: found[1], answer: found[2].trim() } : { who: null, answer: output.trim() };
}

/** Long answers start folded to this many characters. */
const FOLD = 900;

export function askCard(step: Step, other: string | null, open: (url: string) => void): HTMLElement {
  const node = el("article", `ask-card ${step.state}`);
  const { who, answer } = parseAnswer(step.output);
  const name = who ?? other ?? "the other Muse";
  const head = el("div", "ask-head");
  const verb = step.state === "running" ? `Asking ${name}` : step.state === "failed" ? `Could not ask ${name}` : `Asked ${name}`;
  head.append(el("span", "ask-icon"), el("b", "", verb));
  const time = step.state === "running" ? "waiting for the answer…" : step.done_ms ? span(step.done_ms - step.at_ms) : "";
  if (time) head.append(el("span", "ask-time", time));
  node.append(head);
  if (step.detail) node.append(el("p", "ask-q", step.detail));
  if (step.state === "done" && answer) {
    const body = el("div", "body ask-a");
    body.append(markdown(answer, open));
    if (answer.length > FOLD) {
      body.classList.add("folded");
      const more = el("button", "ask-more", "Show the whole answer");
      more.type = "button";
      more.addEventListener("click", () => {
        const folded = body.classList.toggle("folded");
        more.textContent = folded ? "Show the whole answer" : "Show less";
      });
      node.append(body, more);
    } else node.append(body);
  } else if (step.state === "failed" && step.output) {
    node.append(el("p", "ask-error", step.output));
  }
  return node;
}
