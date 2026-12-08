// Asking for a skill or tool by name: type "/" or "@" in the message box, or
// press the button beside it.
import { invoke } from "@tauri-apps/api/core";
import { el } from "./markdown";

export type Mention = { kind: "skill" | "tool"; name: string; title: string; description: string };

/** The "/word" or "@word" being typed just before the cursor. */
export function typing(text: string, cursor: number): { from: number; word: string } | null {
  const found = /(^|\s)[/@]([\w-]*)$/.exec(text.slice(0, cursor));
  return found ? { from: found.index + found[1].length, word: found[2].toLowerCase() } : null;
}

export function matching(all: Mention[], word: string): Mention[] {
  const starts = (m: Mention) => m.title.toLowerCase().startsWith(word) || m.name.toLowerCase().startsWith(word);
  const has = (m: Mention) => `${m.title} ${m.name}`.toLowerCase().includes(word);
  return [...all.filter(starts), ...all.filter((m) => !starts(m) && has(m))];
}

export function createMentions(
  box: HTMLTextAreaElement,
  menu: HTMLElement,
  chips: HTMLElement,
  button: HTMLButtonElement,
  changed: () => void,
  problem: (e: unknown) => void,
) {
  let all: Mention[] = [];
  let picked: Mention[] = [];
  let shown: Mention[] = [];
  let at = 0;
  /** Opened with the button, so everything is listed. */
  let browsing = false;

  const load = () => invoke<Mention[]>("chat_library").then((list) => (all = list), problem);

  function close() {
    menu.hidden = true;
    browsing = false;
    button.setAttribute("aria-expanded", "false");
  }

  function drawChips() {
    chips.replaceChildren(
      ...picked.map((m) => {
        const chip = el("span", "use");
        chip.append(el("small", "", m.kind === "skill" ? "Skill" : "Tool"), el("span", "", m.title));
        const remove = el("button", "", "✕");
        remove.type = "button";
        remove.setAttribute("aria-label", `Remove ${m.title}`);
        remove.addEventListener("click", () => {
          picked = picked.filter((other) => other !== m);
          drawChips();
        });
        chip.append(remove);
        return chip;
      }),
    );
    chips.hidden = !picked.length;
    changed();
  }

  function choose(mention: Mention) {
    if (!picked.some((m) => m.kind === mention.kind && m.name === mention.name)) picked.push(mention);
    const found = typing(box.value, box.selectionStart);
    if (found) {
      const rest = box.value.slice(box.selectionStart);
      box.value = box.value.slice(0, found.from) + rest;
      box.setSelectionRange(found.from, found.from);
    }
    close();
    drawChips();
    box.focus();
  }

  function drawMenu() {
    const found = typing(box.value, box.selectionStart);
    const word = found?.word ?? "";
    shown = found || browsing ? matching(all, word) : [];
    if (!shown.length) {
      menu.hidden = true;
      return;
    }
    at = Math.min(at, shown.length - 1);
    let group = "";
    const nodes: Node[] = [];
    // Skills first, each under its heading.
    shown.sort((a, b) => a.kind.localeCompare(b.kind));
    for (const [i, mention] of shown.entries()) {
      if (mention.kind !== group) {
        group = mention.kind;
        nodes.push(el("h5", "", group === "skill" ? "Skills" : "Tools"));
      }
      const row = el("button", i === at ? "on" : "");
      row.type = "button";
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", String(i === at));
      row.append(el("b", "", mention.title), el("small", "", mention.description));
      // Keep the cursor in the message box.
      row.addEventListener("mousedown", (event) => event.preventDefault());
      row.addEventListener("click", () => choose(mention));
      nodes.push(row);
    }
    menu.replaceChildren(...nodes);
    menu.hidden = false;
    button.setAttribute("aria-expanded", "true");
    menu.querySelector(".on")?.scrollIntoView({ block: "nearest" });
  }

  box.addEventListener("input", () => {
    const found = typing(box.value, box.selectionStart);
    if (!found) return close();
    at = 0;
    if (menu.hidden && !found.word) void load().then(drawMenu);
    else drawMenu();
  });
  box.addEventListener("blur", close);
  button.addEventListener("click", () => {
    if (!menu.hidden) return close();
    browsing = true;
    at = 0;
    box.focus();
    void load().then(drawMenu);
  });

  return {
    /** Keys the open menu takes; true when it used one. */
    key(event: KeyboardEvent): boolean {
      if (menu.hidden) return false;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        at = (at + (event.key === "ArrowDown" ? 1 : shown.length - 1)) % shown.length;
        drawMenu();
      } else if (event.key === "Enter" || event.key === "Tab") choose(shown[at]);
      else if (event.key === "Escape") close();
      else return false;
      event.preventDefault();
      return true;
    },
    get count() {
      return picked.length;
    },
    take(): Mention[] {
      const taken = picked;
      picked = [];
      close();
      drawChips();
      return taken;
    },
    put(items: Mention[]) {
      picked = [...items, ...picked];
      drawChips();
    },
  };
}
