import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { stepTitle, type Taping, type Workflow } from "../workflow";
import { Icon } from "./icons";

/** Takes the top bar's place while you show something: what was seen last,
    and the few things a click cannot say. */
export function RecordBar({ taping, onDone, onPage }: { taping: Taping; onDone: (draft: Workflow | null) => void; onPage: () => void }) {
  const [ending, setEnding] = useState(false);
  const [problem, setProblem] = useState("");
  const last = taping.steps[taping.steps.length - 1];
  const mark = (mark: string) => void invoke("workflow_record_mark", { mark }).catch((e) => setProblem(String(e)));
  async function stop(keep: boolean) {
    setEnding(true);
    try {
      onDone(await invoke<Workflow | null>("workflow_record_stop", { name: taping.title || "New workflow", keep }));
    } catch (e) {
      setProblem(String(e));
      setEnding(false);
    }
  }
  return (
    <header className="top record-bar" aria-label="Recording">
      <div className="pill record-state">
        <span className="record-dot" aria-hidden="true" />
        <button onClick={onPage} title="Show the page">
          <strong>{taping.steps.length === 1 ? "1 step" : `${taping.steps.length} steps`}</strong>
          <span key={taping.steps.length} aria-live="polite">{problem || (last ? stepTitle(last) : "Do it as you always do")}</span>
        </button>
        <button className="icon-button" title="Take the last step back" aria-label="Take the last step back" disabled={taping.steps.length < 2} onClick={() => mark("undo")}><Icon name="undo" /></button>
      </div>
      <div className="pill record-marks">
        <button className="button quiet" title={taping.selected ? "Keep the selected text for later steps" : "Keep what the page says for later steps. Select text to keep only that."} onClick={() => mark("read")}>
          <Icon name="skills" /><span>{taping.selected ? "Keep this text" : "Keep the page"}</span>
        </button>
        <button className="button quiet" title="Stop here for your yes, each time it runs" onClick={() => mark("approve")}><Icon name="hand" /><span>Ask me here</span></button>
        <button className="button quiet" title="Muse reads and chooses the way on" onClick={() => mark("decide")}><Icon name="now" /><span>Muse decides here</span></button>
      </div>
      <span className="top-gap" />
      <div className="pill">
        <button className="button quiet" disabled={ending} onClick={() => void stop(false)}>Throw away</button>
        <button className="button primary" disabled={ending} onClick={() => void stop(true)}>{ending ? "Ending…" : "Done"}</button>
      </div>
    </header>
  );
}
