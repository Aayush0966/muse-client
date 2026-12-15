// What the rest of the app imports from the engine.
import "./styles/base.css";
export { mountBlock, release, sweep, widgetFor } from "./render/lifecycle";
export { htmlFrame, MOST_HTML } from "./render/sandbox";
export { DEFAULTS, MODES, onPrefs, prefsFor, prefsRevision, setPref, styleNote, noteSent } from "./preferences/prefs";
export { LIMITS } from "./core/types";
export type { Host } from "./core/types";
