import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { Page } from "../components/bits";

/** One report to paste when something breaks. The Rust side builds it and
 * strips tokens, passwords, cookies and auth headers (src-tauri/src/debug.rs),
 * so what is shown is exactly what is copied. */
export function DebugView() {
  const [report, setReport] = useState("");
  const [note, setNote] = useState("");
  const load = useCallback(() => {
    invoke<string>("debug_report").then(setReport, (e) => setReport(`Could not build the report: ${e}`));
  }, []);
  useEffect(() => {
    load();
    const timer = setInterval(load, 5000);
    return () => clearInterval(timer);
  }, [load]);
  const exportLogs = () =>
    invoke<string>("debug_export_logs").then(
      (path) => setNote(`Saved to ${path}. Send that file to whoever is helping you.`),
      (e) => setNote(`Could not export logs: ${e}`),
    );
  const copy = () =>
    navigator.clipboard.writeText(report).then(
      () => setNote("Copied. Paste it to whoever is helping you."),
      (e) => setNote(`Could not copy: ${e}`),
    );
  return (
    <Page
      title="Debugger"
      intro="What the app knows about itself, for when something goes wrong. Secrets are removed before anything is shown or copied. Errors, sign-in and WebView events are also written to a rotating log file (path in the report); Export logs saves the report plus log tails as one file to send."
      actions={
        <>
          <button className="button small" onClick={load}>
            Refresh
          </button>
          <button className="button small" onClick={() => void exportLogs()}>
            Export logs
          </button>
          <button className="button primary small" onClick={() => void copy()} disabled={!report}>
            Copy diagnostics
          </button>
        </>
      }
    >
      {note && <p className="debug-note" role="status">{note}</p>}
      <pre className="debug-report">{report || "Reading…"}</pre>
    </Page>
  );
}
