// Every component, listed without loading any of its code. Reading a block
// only needs to know a type exists, which family holds it, and which of its
// props hold child nodes; the family's code is fetched when one is drawn.
// To add a component: add a line here and a definition in its family file.
import type { Family } from "./types";

export type Entry = {
  family: Family;
  title: string;
  summary: string;
  /** Takes `children`. */
  kids?: boolean;
  /** Props that are lists of `{label, children}` panes. */
  slots?: string[];
};

const L = (title: string, summary: string, extra: Partial<Entry> = {}): Entry => ({ family: "layout", title, summary, ...extra });
const C = (title: string, summary: string): Entry => ({ family: "charts", title, summary });
const K = (title: string, summary: string, extra: Partial<Entry> = {}): Entry => ({ family: "controls", title, summary, ...extra });
const D = (title: string, summary: string): Entry => ({ family: "diagrams", title, summary });
const M = (title: string, summary: string): Entry => ({ family: "calculators", title, summary });
const V = (title: string, summary: string): Entry => ({ family: "developer", title, summary });
const E = (title: string, summary: string): Entry => ({ family: "learning", title, summary });
const G = (title: string, summary: string): Entry => ({ family: "entertainment", title, summary });
const P = (title: string, summary: string): Entry => ({ family: "productivity", title, summary });
const S = (title: string, summary: string): Entry => ({ family: "system", title, summary });
const R = (title: string, summary: string): Entry => ({ family: "media", title, summary });

export const CATALOG: Record<string, Entry> = {
  // Layout and presentation
  text: L("Text", "A paragraph; {{ }} fills in values."),
  heading: L("Heading", "A small section heading."),
  md: L("Markdown", "Markdown text with {{ }} values."),
  card: L("Card", "A titled surface holding other components.", { kids: true }),
  box: L("Container", "An unstyled group.", { kids: true }),
  hstack: L("Horizontal stack", "Children in a row.", { kids: true }),
  vstack: L("Vertical stack", "Children in a column.", { kids: true }),
  grid: L("Grid", "Responsive grid of children.", { kids: true }),
  divider: L("Divider", "A thin rule, optionally labelled."),
  section: L("Section", "A heading with content below it.", { kids: true }),
  tabs: L("Tabs", "Panes shown one at a time.", { slots: ["tabs"] }),
  accordion: L("Accordion", "Expandable items.", { slots: ["items"] }),
  expand: L("Expandable", "One block of content that folds.", { kids: true }),
  split: L("Split panel", "Two panes side by side, resizable.", { slots: ["panes"] }),
  carousel: L("Carousel", "Slides shown one at a time.", { slots: ["slides"] }),
  tooltip: L("Tooltip", "Content with a hint on hover.", { kids: true }),
  popover: L("Popover", "A button that opens a small panel.", { kids: true }),
  modal: L("Modal", "A button that opens a dialog.", { kids: true }),
  metric: L("Metric", "A number with a label and an optional change."),
  badge: L("Badge", "A short status label."),
  avatar: L("Avatar", "Initials or a picture in a circle."),
  callout: L("Callout", "A highlighted note.", { kids: true }),
  progress: L("Progress", "A bar or ring showing how far."),
  // Data visualisation
  chart: C("Chart", "Bar, line, area, pie, donut, scatter, radar, heatmap or histogram."),
  spark: C("Sparkline", "A tiny line for a trend."),
  gauge: C("Gauge", "A dial for one value in a range."),
  table: C("Table", "Sortable, filterable rows."),
  compare: C("Comparison table", "Options side by side, best marked."),
  stat: C("Statistic cards", "A row of big numbers."),
  // Controls
  button: K("Button", "Runs actions when pressed."),
  buttons: K("Button group", "Several buttons, one row."),
  slider: K("Slider", "A number in a range."),
  range: K("Range slider", "A low and a high value."),
  checkbox: K("Checkbox", "On or off."),
  radio: K("Radio buttons", "One of a few."),
  toggle: K("Toggle", "A switch."),
  select: K("Dropdown", "One of a list."),
  multiselect: K("Multi-select", "Several of a list."),
  input: K("Text input", "One line of text."),
  number: K("Number input", "A number with steps."),
  date: K("Date picker", "A date."),
  time: K("Time picker", "A time of day."),
  search: K("Search", "A search box."),
  segmented: K("Segmented control", "One of a few, in a row."),
  form: K("Form", "Controls that are sent together.", { kids: true }),
  reset: K("Reset", "Puts the widget back to how it began."),
  // Visual explanations
  diagram: D("Diagram", "Flowchart, tree, architecture, mind map, network, process, ER or sequence diagram."),
  timeline: D("Timeline", "Events in order."),
  steps: D("Step-by-step", "A walk through, one step at a time."),
  algo: D("Algorithm", "Sorting and searching, animated."),
  svg: D("SVG drawing", "A safe set of shapes."),
  // Mini apps
  calc: M("Calculator", "Budget, savings, loan, percent, estimator or converter; or your own."),
  timer: M("Timer", "Counts down."),
  stopwatch: M("Stopwatch", "Counts up, with laps."),
  pomodoro: M("Pomodoro", "Focus and break cycles."),
  plot: M("Function plot", "Graph of an expression with sliders."),
  // Developer
  terminal: V("Terminal output", "Command output."),
  logs: V("Log viewer", "Searchable, level-coloured log lines."),
  code: V("Code", "Highlighted code, optionally editable."),
  diff: V("Diff", "Changes between two texts, or a patch."),
  filetree: V("File tree", "Folders and files."),
  json: V("JSON explorer", "Expandable JSON."),
  http: V("HTTP request", "A request and its response."),
  tests: V("Test results", "Pass, fail and skip counts with cases."),
  deploy: V("Deployment", "Stages of a deployment."),
  gitgraph: V("Git branches", "Branches and commits."),
  commits: V("Commit history", "A list of commits."),
  deps: V("Dependencies", "A tree of packages."),
  trace: V("Stack trace", "An error with expandable frames."),
  // Learning
  quiz: E("Quiz", "Questions with answers and feedback."),
  flashcards: E("Flashcards", "Cards that flip."),
  fill: E("Fill in the blanks", "A sentence with gaps."),
  lesson: E("Lesson", "Steps of explanation and practice."),
  // Games
  match: G("Matching", "Pair things up."),
  memory: G("Memory", "Find the matching cards."),
  slide: G("Sliding puzzle", "Order the tiles."),
  sim: G("Simulation", "Projectile, orbit, pendulum or wave with sliders."),
  order: G("Ordering puzzle", "Put items in the right order."),
  // Productivity
  checklist: P("Checklist", "Items to tick off; kept."),
  kanban: P("Kanban board", "Cards in columns you can move."),
  roadmap: P("Roadmap", "Phases over time."),
  calendar: P("Calendar", "A month with marked days."),
  schedule: P("Daily schedule", "A day by the hour."),
  habits: P("Habit tracker", "Days done, per habit."),
  goals: P("Goals", "Progress toward targets."),
  matrix: P("Decision matrix", "Weighted scores per option."),
  notes: P("Notes", "A note that is saved."),
  milestones: P("Milestones", "Dated goals with status."),
  // Computer
  system_monitor: S("System monitor", "Live CPU, memory, GPU, disk, battery, network, processes, apps, storage, sensors, services or info."),
  // Media
  gallery: R("Gallery", "Pictures to browse."),
  imgcompare: R("Before and after", "Drag to compare two pictures."),
  zoom: R("Zoom viewer", "One picture, pan and zoom."),
  video: R("Video", "A video file from Muse's computer."),
  audio: R("Audio", "An audio file from Muse's computer."),
  file: R("File card", "A file Muse made."),
  pdf: R("Document preview", "A PDF or document Muse made."),
  link: R("Link card", "A website, opened on request."),
};

/** Short forms: a type that is really another with one prop set. */
export const ALIASES: Record<string, { type: string; set: Record<string, unknown> }> = {
  ...Object.fromEntries(["bar", "hbar", "line", "area", "pie", "donut", "scatter", "radar", "heatmap", "histogram"].map((v) => [v, { type: "chart", set: { variant: v } }])),
  sparkline: { type: "spark", set: {} },
  tasks: { type: "checklist", set: {} },
  ...Object.fromEntries(["flow", "tree", "arch", "mindmap", "network", "process", "er", "sequence"].map((k) => [k, { type: "diagram", set: { kind: k } }])),
  ...Object.fromEntries(["budget", "savings", "loan", "percent", "estimator", "converter"].map((k) => [k, { type: "calc", set: { preset: k } }])),
  practice: { type: "quiz", set: { practice: true } },
  ...Object.fromEntries(["cpu", "ram", "gpu", "disk", "battery", "processes", "apps", "storage", "sysinfo", "services", "temps"].map((v) => [v, { type: "system_monitor", set: { view: v === "ram" ? "memory" : v } }])),
  netmon: { type: "system_monitor", set: { view: "network" } },
};

/** The type a name stands for, with the props the short form sets. */
export function canonical(type: string): { type: string; set: Record<string, unknown> } {
  return Object.prototype.hasOwnProperty.call(ALIASES, type) ? ALIASES[type] : { type, set: {} };
}

export const known = (type: string) => Object.prototype.hasOwnProperty.call(CATALOG, type);
