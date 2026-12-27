import { invoke } from "@tauri-apps/api/core";
import { useRef, useState, type ReactNode } from "react";
import { Switch } from "../components/bits";
import { Icon } from "../components/icons";
import { END, KINDS, namesFor, OPS, stepTitle, type Branch, type Choice, type Input, type Kind, type Op, type Problem, type Step, type Target, type Test, type Workflow } from "../workflow";

export function emptyWorkflow(): Workflow {
  return { id: "", name: "New workflow", about: "", inputs: [], steps: [newStep("open", [])], version: 0, made_by: "you", note: "", updated_at: 0 };
}

const FRESH: Record<Kind, Partial<Step>> = {
  open: { url: "" },
  click: { target: {}, ask: false },
  type: { target: {}, text: "", submit: false },
  select: { target: {}, option: "" },
  key: { key: "Enter" },
  wait: { text: "", url: "", gone: false, seconds: 20 },
  read: { target: {}, save: "page" },
  app_focus: { app: "vesktop" },
  app_key: { app: "vesktop", key: "ctrl+k" },
  app_type: { app: "vesktop", text: "", submit: false },
  app_check: { app: "vesktop", text: "", mode: "contains", save: "seen" },
  app_pick: { app: "vesktop", text: "", save: "picked" },
  command: { argv: [], cwd: "", seconds: 60, save: "result" },
  check: { branches: [{ label: "", left: "", op: "contains", right: "", next: END }] },
  decide: { question: "", about: "", options: [{ label: "Yes", when: "", next: "" }, { label: "No", when: "", next: END }] },
  write: { prompt: "", save: "text" },
  approve: { message: "", detail: "" },
  handoff: { message: "", signed_in: true, until_text: "" },
  finish: { message: "", failed: false },
};

function newStep(kind: Kind, steps: Step[]): Step {
  let n = 1;
  while (steps.some((s) => s.id === `${kind}-${n}`)) n++;
  const fresh = structuredClone(FRESH[kind]);
  // Two steps that keep under one name would hide one another.
  if (fresh.save) {
    let k = 1;
    while (steps.some((s) => s.save === (k > 1 ? `${fresh.save}_${k}` : fresh.save))) k++;
    if (k > 1) fresh.save = `${fresh.save}_${k}`;
  }
  return { id: `${kind}-${n}`, kind, title: "", save: "", next: "", on_error: "stop", ...fresh };
}

/** What changed, for the list of versions. */
export function changeNote(was: Workflow | undefined, now: Workflow): string {
  if (!was) return "First version";
  const parts: string[] = [];
  const list = (word: string, steps: Step[]) => steps.length && parts.push(`${word} ${steps.length > 2 ? `${steps.length} steps` : steps.map((s) => `“${stepTitle(s)}”`).join(" and ")}`);
  list("Added", now.steps.filter((s) => !was.steps.some((o) => o.id === s.id)));
  list("Removed", was.steps.filter((s) => !now.steps.some((o) => o.id === s.id)));
  list("Changed", now.steps.filter((s) => was.steps.some((o) => o.id === s.id && JSON.stringify(o) !== JSON.stringify(s))));
  if (JSON.stringify(was.inputs) !== JSON.stringify(now.inputs)) parts.push("Changed what it asks for");
  if (!parts.length) parts.push(was.name === now.name && was.about === now.about ? "Changed the order" : "Changed its name or description");
  return parts.join(". ");
}

function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label className="edit-row">
      <span>{label}</span>
      {children}
      {hint && <small>{hint}</small>}
    </label>
  );
}

function Toggle({ label, on, onChange }: { label: string; on: boolean; onChange: (on: boolean) => void }) {
  return (
    <div className="edit-toggle">
      <span>{label}</span>
      <Switch label={label} on={on} onChange={onChange} />
    </div>
  );
}

function Text({ value, onChange, placeholder, long = false, mono = false }: { value: string; onChange: (v: string) => void; placeholder?: string; long?: boolean; mono?: boolean }) {
  return long ? (
    <textarea className={`field area${mono ? " mono" : ""}`} rows={3} value={value} placeholder={placeholder} spellCheck={!mono} onChange={(e) => onChange(e.target.value)} />
  ) : (
    <input className={`field${mono ? " mono" : ""}`} value={value} placeholder={placeholder} spellCheck={false} onChange={(e) => onChange(e.target.value)} />
  );
}

/** Where to go: the step below, any other step, or the end. */
function Goto({ flow, step, value, onChange }: { flow: Workflow; step: Step; value: string; onChange: (next: string) => void }) {
  const below = flow.steps[flow.steps.findIndex((s) => s.id === step.id) + 1];
  return (
    <select className="field" value={value} onChange={(e) => onChange(e.target.value)}>
      <option value="">{below ? `Next: ${stepTitle(below)}` : "The end"}</option>
      {flow.steps.filter((s) => s.id !== step.id).map((s) => <option key={s.id} value={s.id}>{stepTitle(s)}</option>)}
      {below && <option value={END}>End the run</option>}
      {value && value !== END && !flow.steps.some((s) => s.id === value) && <option value={value}>A step that is gone</option>}
    </select>
  );
}

function TestFields({ test, onChange }: { test: Test; onChange: (t: Test) => void }) {
  const alone = test.op === "empty" || test.op === "not_empty";
  return (
    <div className="edit-test">
      <Text value={test.left} placeholder="{{name}}" mono onChange={(left) => onChange({ ...test, left })} />
      <select className="field" aria-label="Rule" value={test.op} onChange={(e) => onChange({ ...test, op: e.target.value as Op })}>
        {Object.entries(OPS).map(([op, words]) => <option key={op} value={op}>{words}</option>)}
      </select>
      {!alone && <Text value={test.right} placeholder="Value" onChange={(right) => onChange({ ...test, right })} />}
    </div>
  );
}

function TargetFields({ target, onChange, whole }: { target: Target; onChange: (t: Target) => void; whole?: boolean }) {
  return (
    <>
      <Row label={whole ? "Which part (empty: the whole page)" : "Words on it"} hint={whole ? undefined : "Used to find it again when the page has changed."}>
        <Text value={target.text ?? ""} placeholder={whole ? "Words it starts with" : "Save changes"} onChange={(text) => onChange({ ...target, text })} />
      </Row>
      <Row label="Its address in the page (CSS selector)" hint="Recorded for you. It is tried first.">
        <Text mono value={target.selector ?? ""} placeholder="#save" onChange={(selector) => onChange({ ...target, selector })} />
      </Row>
    </>
  );
}

/** Words of a command: quotes keep words together, as in a terminal. */
export function splitWords(line: string): string[] {
  const words: string[] = [];
  let word: string | null = null;
  let quote = "";
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (quote) {
      if (c === quote) quote = "";
      else if (c === "\\" && quote === '"' && '"\\'.includes(line[i + 1])) word += line[++i];
      else word += c;
    } else if (c === '"' || c === "'") {
      quote = c;
      word ??= "";
    } else if (/\s/.test(c)) {
      if (word !== null) words.push(word);
      word = null;
    } else word = (word ?? "") + c;
  }
  if (word !== null) words.push(word);
  return words;
}
export const joinWords = (argv: string[]) => argv.map((w) => (/^[^\s"'\\]+$/.test(w) ? w : w.includes("'") ? `"${w.replace(/(["\\])/g, "\\$1")}"` : `'${w}'`)).join(" ");

function CommandLine({ argv, onChange }: { argv: string[]; onChange: (argv: string[]) => void }) {
  // What is typed stays as typed; the words follow it.
  const [line, setLine] = useState(() => joinWords(argv));
  const said = useRef(argv);
  if (JSON.stringify(said.current) !== JSON.stringify(argv)) {
    said.current = argv;
    if (JSON.stringify(splitWords(line)) !== JSON.stringify(argv)) setLine(joinWords(argv));
  }
  return <Text long mono value={line} placeholder="gh api repos/{{repo}}" onChange={(text) => {
    setLine(text);
    said.current = splitWords(text);
    onChange(said.current);
  }} />;
}

function StepFields({ flow, step, set }: { flow: Workflow; step: Step; set: (change: Partial<Step>) => void }) {
  const target = (whole = false) => <TargetFields whole={whole} target={step.target ?? {}} onChange={(target) => set({ target })} />;
  switch (step.kind) {
    case "open":
      return <Row label="Address"><Text value={step.url ?? ""} placeholder="https://" onChange={(url) => set({ url })} /></Row>;
    case "click":
      return <>{target()}<Toggle label="Ask me before it clicks" on={!!step.ask} onChange={(ask) => set({ ask })} /></>;
    case "type":
      return <>{target()}<Row label="What to type"><Text value={step.text ?? ""} onChange={(text) => set({ text })} /></Row><Toggle label="Press Enter after it" on={!!step.submit} onChange={(submit) => set({ submit })} /></>;
    case "select":
      return <>{target()}<Row label="Entry to choose"><Text value={step.option ?? ""} onChange={(option) => set({ option })} /></Row></>;
    case "key":
      return <Row label="Key"><Text value={step.key ?? ""} placeholder="Enter" onChange={(key) => set({ key })} /></Row>;
    case "wait":
      return (
        <>
          <Row label="Until the page says"><Text value={step.text ?? ""} onChange={(text) => set({ text })} /></Row>
          <Row label="Or its address contains"><Text value={step.url ?? ""} onChange={(url) => set({ url })} /></Row>
          <Toggle label="Wait until it is gone instead" on={!!step.gone} onChange={(gone) => set({ gone })} />
          <Row label="Seconds at most"><input className="field" type="number" min={1} max={300} value={step.seconds ?? 20} onChange={(e) => set({ seconds: Number(e.target.value) || 1 })} /></Row>
        </>
      );
    case "read":
      return target(true);
    case "app_focus":
      return <Row label="App window class" hint="As Hyprland names it, e.g. vesktop for Discord. Desktop access must be on in Settings."><Text mono value={step.app ?? ""} placeholder="vesktop" onChange={(app) => set({ app })} /></Row>;
    case "app_key":
      return <><Row label="App window class"><Text mono value={step.app ?? ""} placeholder="vesktop" onChange={(app) => set({ app })} /></Row><Row label="Key"><Text mono value={step.key ?? ""} placeholder="ctrl+k" onChange={(key) => set({ key })} /></Row></>;
    case "app_type":
      return <><Row label="App window class"><Text mono value={step.app ?? ""} placeholder="vesktop" onChange={(app) => set({ app })} /></Row><Row label="What to type"><Text value={step.text ?? ""} onChange={(text) => set({ text })} /></Row><Toggle label="Press Enter after it" on={!!step.submit} onChange={(submit) => set({ submit })} /></>;
    case "app_check":
      return (
        <>
          <Row label="App window class"><Text mono value={step.app ?? ""} placeholder="vesktop" onChange={(app) => set({ app })} /></Row>
          <Row label="Should it show"><Text value={step.text ?? ""} placeholder="{{friend}}" onChange={(text) => set({ text })} /></Row>
          <Row label="Where to look" hint="Keeps yes or no. “Search field” proves whose DM is open.">
            <select className="field" value={step.mode || "contains"} onChange={(e) => set({ mode: e.target.value })}>
              <option value="contains">Anywhere on screen</option>
              <option value="search">Its Search field</option>
              <option value="title">Window title</option>
            </select>
          </Row>
        </>
      );
    case "app_pick":
      return <><Row label="App window class"><Text mono value={step.app ?? ""} placeholder="vesktop" onChange={(app) => set({ app })} /></Row><Row label="Exact entry to pick" hint="Reads the list on screen. No exact row: it stops and lists what was shown."><Text value={step.text ?? ""} placeholder="{{friend}}" onChange={(text) => set({ text })} /></Row></>;
    case "command":
      return (
        <>
          <Row label="Command" hint="It runs directly, without a shell. One that changes something asks you first.">
            <CommandLine key={step.id} argv={step.argv ?? []} onChange={(argv) => set({ argv })} />
          </Row>
          <Row label="Folder (empty: your home)"><Text mono value={step.cwd ?? ""} onChange={(cwd) => set({ cwd })} /></Row>
          <Row label="Seconds at most"><input className="field" type="number" min={1} max={600} value={step.seconds ?? 60} onChange={(e) => set({ seconds: Number(e.target.value) || 1 })} /></Row>
          <Toggle label="Run it again until something is true" on={!!step.until} onChange={(on) => set({ until: on ? { left: "{{output}}", op: "contains", right: "", every: 10, up_to: 1800 } : undefined })} />
          {step.until && (
            <>
              <TestFields test={step.until} onChange={(t) => set({ until: { ...step.until!, ...t } })} />
              <div className="edit-pair">
                <Row label="Every (seconds)"><input className="field" type="number" min={1} value={step.until.every} onChange={(e) => set({ until: { ...step.until!, every: Number(e.target.value) || 1 } })} /></Row>
                <Row label="For at most"><input className="field" type="number" min={1} value={step.until.up_to} onChange={(e) => set({ until: { ...step.until!, up_to: Number(e.target.value) || 1 } })} /></Row>
              </div>
            </>
          )}
        </>
      );
    case "check": {
      const branches = step.branches ?? [];
      const put = (i: number, b: Partial<Branch>) => set({ branches: branches.map((o, k) => (k === i ? { ...o, ...b } : o)) });
      return (
        <>
          <p className="edit-note">The first rule that is true decides the way. If none is, it goes the usual way.</p>
          {branches.map((b, i) => (
            <fieldset key={i} className="edit-way">
              <div className="edit-way-head">
                <Text value={b.label} placeholder="Name of this way" onChange={(label) => put(i, { label })} />
                <button type="button" className="icon-button" aria-label="Remove this way" title="Remove this way" onClick={() => set({ branches: branches.filter((_, k) => k !== i) })}><Icon name="close" size={14} /></button>
              </div>
              <TestFields test={b} onChange={(t) => put(i, t)} />
              <Goto flow={flow} step={step} value={b.next} onChange={(next) => put(i, { next })} />
            </fieldset>
          ))}
          <button type="button" className="button small" onClick={() => set({ branches: [...branches, { label: "", left: "", op: "contains", right: "", next: END }] })}>Add a way</button>
        </>
      );
    }
    case "decide": {
      const options = step.options ?? [];
      const put = (i: number, o: Partial<Choice>) => set({ options: options.map((was, k) => (k === i ? { ...was, ...o } : was)) });
      return (
        <>
          <Row label="Question"><Text long value={step.question ?? ""} placeholder="Is this safe to merge?" onChange={(question) => set({ question })} /></Row>
          <Row label="What Muse reads for it"><Text long value={step.about ?? ""} placeholder="{{page}}" onChange={(about) => set({ about })} /></Row>
          <p className="edit-note">Muse can only pick one of these. When it is unsure, you are asked.</p>
          {options.map((o, i) => (
            <fieldset key={i} className="edit-way">
              <div className="edit-way-head">
                <Text value={o.label} placeholder="Option" onChange={(label) => put(i, { label })} />
                <button type="button" className="icon-button" aria-label="Remove this option" title="Remove this option" onClick={() => set({ options: options.filter((_, k) => k !== i) })}><Icon name="close" size={14} /></button>
              </div>
              <Text value={o.when} placeholder="When is it the right one?" onChange={(when) => put(i, { when })} />
              <Goto flow={flow} step={step} value={o.next} onChange={(next) => put(i, { next })} />
            </fieldset>
          ))}
          <button type="button" className="button small" onClick={() => set({ options: [...options, { label: "", when: "", next: "" }] })}>Add an option</button>
        </>
      );
    }
    case "write":
      return <Row label="What Muse should write"><Text long value={step.prompt ?? ""} placeholder="Summarise {{page}} in three lines" onChange={(prompt) => set({ prompt })} /></Row>;
    case "approve":
      return (
        <>
          <Row label="Question to you"><Text value={step.message ?? ""} placeholder="Merge this?" onChange={(message) => set({ message })} /></Row>
          <Row label="What to show with it" hint="If a command follows, its exact line is added, and your yes covers only that line."><Text long value={step.detail ?? ""} onChange={(detail) => set({ detail })} /></Row>
        </>
      );
    case "handoff":
      return (
        <>
          <Row label="What you should do"><Text value={step.message ?? ""} placeholder="Sign in to your mail" onChange={(message) => set({ message })} /></Row>
          <Toggle label="Go on once I am signed in" on={!!step.signed_in} onChange={(signed_in) => set({ signed_in })} />
          <Row label="Or once the page says"><Text value={step.until_text ?? ""} onChange={(until_text) => set({ until_text })} /></Row>
        </>
      );
    case "finish":
      return (
        <>
          <Row label="What it tells you"><Text long value={step.message ?? ""} onChange={(message) => set({ message })} /></Row>
          <Toggle label="This ending means it did not work" on={!!step.failed} onChange={(failed) => set({ failed })} />
        </>
      );
  }
}

/** The one place a value's name can be put into the field last used. */
function Names({ flow, step }: { flow: Workflow; step?: Step }) {
  const field = useRef<HTMLInputElement | HTMLTextAreaElement | null>(null);
  const names = namesFor(flow, step);
  return (
    <div
      className="edit-names"
      onPointerDownCapture={() => {
        const at = document.activeElement;
        field.current = (at instanceof HTMLInputElement && at.type !== "number") || at instanceof HTMLTextAreaElement ? at : field.current?.isConnected ? field.current : null;
      }}
    >
      <span>Values you can use</span>
      {names.map((n) => (
        <button
          key={n.name}
          type="button"
          title={n.from}
          onPointerDown={(e) => e.preventDefault()}
          onClick={() => {
            const el = field.current;
            if (!el) return;
            const [a, b] = [el.selectionStart ?? el.value.length, el.selectionEnd ?? el.value.length];
            const put = `{{${n.name}}}`;
            // React hears a change only through the element's own setter.
            Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value")!.set!.call(el, el.value.slice(0, a) + put + el.value.slice(b));
            el.dispatchEvent(new Event("input", { bubbles: true }));
            el.focus();
            el.setSelectionRange(a + put.length, a + put.length);
          }}
        >
          {n.name}
        </button>
      ))}
    </div>
  );
}

function InputsEditor({ flow, onChange }: { flow: Workflow; onChange: (f: Workflow) => void }) {
  const put = (i: number, change: Partial<Input>) => onChange({ ...flow, inputs: flow.inputs.map((o, k) => (k === i ? { ...o, ...change } : o)) });
  return (
    <>
      <h3>What it asks for</h3>
      {flow.inputs.length === 0 && <p className="edit-note">Nothing: it runs the same way every time. Add an input for what changes from run to run.</p>}
      {flow.inputs.map((input, i) => (
        <fieldset key={i} className="edit-way">
          <div className="edit-way-head">
            <Text value={input.label} placeholder="Repository" onChange={(label) => put(i, { label })} />
            <button type="button" className="icon-button" aria-label="Remove this input" title="Remove this input" onClick={() => onChange({ ...flow, inputs: flow.inputs.filter((_, k) => k !== i) })}><Icon name="close" size={14} /></button>
          </div>
          <div className="edit-pair">
            <Row label="Name in steps"><Text mono value={input.name} placeholder="repo" onChange={(name) => put(i, { name: name.toLowerCase().replace(/[^a-z0-9_]/g, "_") })} /></Row>
            <Row label="Kind">
              <select className="field" value={input.kind} onChange={(e) => put(i, { kind: e.target.value as Input["kind"], ...(e.target.value === "secret" ? { default: "" } : {}) })}>
                <option value="text">Text</option>
                <option value="number">Number</option>
                <option value="choice">Choice</option>
                <option value="secret">Secret</option>
              </select>
            </Row>
          </div>
          {input.kind === "choice" && <Row label="Choices, one on each line"><Text long value={input.options.join("\n")} onChange={(t) => put(i, { options: t.split("\n") })} /></Row>}
          {input.kind === "secret" ? <p className="edit-note">Typed for every run and never saved.</p> : <Row label="Usually"><Text value={input.default} onChange={(v) => put(i, { default: v })} /></Row>}
          <Row label="Hint"><Text value={input.hint} onChange={(hint) => put(i, { hint })} /></Row>
          <Toggle label="It cannot run without this" on={input.required} onChange={(required) => put(i, { required })} />
        </fieldset>
      ))}
      <button
        type="button"
        className="button small"
        onClick={() => {
          let n = flow.inputs.length + 1;
          while (flow.inputs.some((x) => x.name === `input_${n}`)) n++;
          onChange({ ...flow, inputs: [...flow.inputs, { name: `input_${n}`, label: "", kind: "text", default: "", required: true, options: [], hint: "" }] });
        }}
      >
        Add an input
      </button>
    </>
  );
}

function KindPicker({ onPick, onClose }: { onPick: (kind: Kind) => void; onClose: () => void }) {
  return (
    <div className="kind-picker">
      <div className="edit-way-head">
        <h3>Add which step?</h3>
        <button type="button" className="icon-button" aria-label="Close" onClick={onClose}><Icon name="close" size={14} /></button>
      </div>
      {(Object.keys(KINDS) as Kind[]).map((kind) => (
        <button key={kind} type="button" onClick={() => onPick(kind)}>
          <Icon name={KINDS[kind].icon} size={18} />
          <span>
            <strong>{KINDS[kind].name}</strong>
            <small>{KINDS[kind].what}</small>
          </span>
        </button>
      ))}
    </div>
  );
}

/** The panel beside the path while editing: one step, or the workflow. */
export function EditPanel({ flow, picked, problems, account, muse, onPick, onChange }: {
  flow: Workflow;
  picked: string | null;
  problems: Problem[];
  account: string;
  /** The Muse's name, while it can be asked. */
  muse: string | null;
  onPick: (step: string | null) => void;
  onChange: (flow: Workflow) => void;
}) {
  const [adding, setAdding] = useState(false);
  const [wish, setWish] = useState("");
  const [asking, setAsking] = useState(false);
  const [refused, setRefused] = useState("");
  const at = flow.steps.findIndex((s) => s.id === picked);
  const step = flow.steps[at] as Step | undefined;
  const mine = problems.filter((p) => p.step === (step?.id ?? null));
  const set = (change: Partial<Step>) => onChange({ ...flow, steps: flow.steps.map((s) => (s.id === step!.id ? { ...s, ...change } : s)) });

  const add = (kind: Kind) => {
    const made = newStep(kind, flow.steps);
    const i = step ? at + 1 : flow.steps.length;
    const steps = [...flow.steps];
    // Put into the line where it belongs: what came next still does.
    if (step && step.next && kind !== "finish") {
      made.next = step.next;
      steps[at] = { ...step, next: "" };
    }
    steps.splice(i, 0, made);
    onChange({ ...flow, steps });
    setAdding(false);
    onPick(made.id);
  };
  const remove = () => {
    const goes = step!.next || flow.steps[at + 1]?.id || END;
    const to = (next: string) => (next === step!.id ? goes : next);
    const steps = flow.steps.filter((s) => s.id !== step!.id).map((s) => ({
      ...s,
      next: to(s.next),
      ...(s.branches ? { branches: s.branches.map((b) => ({ ...b, next: to(b.next) })) } : {}),
      ...(s.options ? { options: s.options.map((o) => ({ ...o, next: to(o.next) })) } : {}),
    }));
    onChange({ ...flow, steps });
    onPick(null);
  };
  const move = (by: number) => {
    const steps = [...flow.steps];
    steps.splice(at + by, 0, ...steps.splice(at, 1));
    onChange({ ...flow, steps });
  };
  async function change() {
    if (!wish.trim() || asking) return;
    setAsking(true);
    setRefused("");
    try {
      onChange(await invoke<Workflow>("workflow_change", { workflow: flow, wish, account }));
      setWish("");
      onPick(null);
    } catch (e) {
      setRefused(`Muse did not change it: ${e}`);
    }
    setAsking(false);
  }

  if (adding) return <KindPicker onPick={add} onClose={() => setAdding(false)} />;
  return (
    <div className="edit">
      {step ? (
        <>
          <div className="edit-way-head">
            <h2>{KINDS[step.kind].name}</h2>
            <button type="button" className="icon-button" title="Earlier" aria-label="Move it earlier" disabled={at === 0} onClick={() => move(-1)}><Icon name="back" size={15} /></button>
            <button type="button" className="icon-button" title="Later" aria-label="Move it later" disabled={at === flow.steps.length - 1} onClick={() => move(1)}><Icon name="forward" size={15} /></button>
            <button type="button" className="icon-button" title="Remove this step" aria-label="Remove this step" disabled={flow.steps.length === 1} onClick={remove}><Icon name="trash" size={15} /></button>
          </div>
          {mine.map((p) => <p key={p.text} className="error">{p.text}</p>)}
          <Row label="Name"><Text value={step.title} placeholder={stepTitle(step)} onChange={(title) => set({ title })} /></Row>
          <StepFields flow={flow} step={step} set={set} />
          {["read", "command", "write", "decide", "open", "app_focus", "app_check", "app_pick"].includes(step.kind) && (
            <Row label="Keep the result as" hint={step.save ? `Later steps use it as {{${step.save}}}.` : "Name it to use it in later steps."}>
              <Text mono value={step.save} onChange={(save) => set({ save: save.toLowerCase().replace(/[^a-z0-9_]/g, "_") })} />
            </Row>
          )}
          {step.kind !== "finish" && step.kind !== "decide" && (
            <Row label={step.kind === "check" ? "The usual way" : "Then"}><Goto flow={flow} step={step} value={step.next} onChange={(next) => set({ next })} /></Row>
          )}
          {!["finish", "check", "decide", "approve"].includes(step.kind) && (
            <Toggle label="If it goes wrong, go on without it" on={step.on_error === "skip"} onChange={(on) => set({ on_error: on ? "skip" : "stop" })} />
          )}
          {step.kind !== "finish" && <Names flow={flow} step={step} />}
          <button type="button" className="button" onClick={() => setAdding(true)}><Icon name="plus" size={14} />Add a step after this</button>
          <button type="button" className="link-button" onClick={() => onPick(null)}>Back to the whole workflow</button>
        </>
      ) : (
        <>
          <Row label="Name"><Text value={flow.name} onChange={(name) => onChange({ ...flow, name })} /></Row>
          <Row label="What it does" hint="Muse reads this to know when to use it."><Text long value={flow.about} onChange={(about) => onChange({ ...flow, about })} /></Row>
          {mine.map((p) => <p key={p.text} className="error">{p.text}</p>)}
          {muse && (
            <div className="edit-muse">
              <Row label={`Tell ${muse} what to change`}>
                <Text long value={wish} placeholder="Also ask me before it merges" onChange={setWish} />
              </Row>
              <button type="button" className="button" disabled={!wish.trim() || asking} onClick={() => void change()}>{asking ? `${muse} is changing it…` : "Change it"}</button>
              {asking && <div className="thread busy" />}
              {refused && <p className="error" role="alert">{refused}</p>}
            </div>
          )}
          <InputsEditor flow={flow} onChange={onChange} />
          <button type="button" className="button" onClick={() => setAdding(true)}><Icon name="plus" size={14} />Add a step at the end</button>
          <p className="edit-note">Pick a step on the path to change it.</p>
        </>
      )}
    </div>
  );
}
