// Whole documents for the playground: what a real reply might contain, each a
// different mix of families. They are examples, not data: anything numeric in
// them is made up and the playground says so.
export type Scenario = { id: string; title: string; about: string; source: string };

const j = (v: unknown) => JSON.stringify(v, null, 1);

export const SCENARIOS: Scenario[] = [
  {
    id: "budget",
    title: "Budget planner",
    about: "A calculator preset with sliders, results and a chart.",
    source: j({ type: "calc", preset: "budget", currency: "$", values: { income: 4200, expenses: 3100 } }),
  },
  {
    id: "savings-lab",
    title: "Savings what-if",
    about: "Controls, derived values, a chart that follows them.",
    source: j({
      v: 1,
      title: "Savings what-if",
      explain: "Each slider changes the chart and the result below it.",
      state: { monthly: 300, rate: 5, years: 12 },
      derive: { end: "round(grow(0, monthly, rate, years))", put: "monthly * years * 12" },
      ui: {
        type: "vstack",
        children: [
          { type: "slider", id: "monthly", label: "Per month", min: 0, max: 2000, step: 25, prefix: "$" },
          { type: "slider", id: "rate", label: "Yearly return", min: 0, max: 12, step: 0.1, unit: "%" },
          { type: "slider", id: "years", label: "Years", min: 1, max: 40 },
          { type: "hstack", children: [{ type: "metric", label: "End value", value: "{{ end }}", prefix: "$" }, { type: "metric", label: "You put in", value: "{{ put }}", prefix: "$", tone: "neutral" }, { type: "metric", label: "Growth", value: "{{ end - put }}", prefix: "$", tone: "good" }] },
          { type: "chart", variant: "area", height: 180, data: "{{ growth(0, monthly, rate, years) }}", prefix: "$" },
        ],
      },
    }),
  },
  {
    id: "architecture",
    title: "Request flow",
    about: "A diagram with details on click, then a step-through.",
    source: j({
      type: "vstack",
      children: [
        { type: "diagram", kind: "arch", nodes: [{ id: "b", label: "Browser", detail: "Sends the request with a session cookie." }, { id: "cdn", label: "CDN", detail: "Serves cached assets." }, { id: "api", label: "API", group: "backend", detail: "Checks the session, runs the query." }, { id: "db", label: "Database", shape: "db", group: "backend" }], edges: [["b", "cdn", "assets"], ["b", "api", "requests"], ["api", "db", "SQL"]] },
        { type: "steps", steps: [{ title: "Request", text: "The browser asks the API for the page's data." }, { title: "Check", text: "The API reads the session cookie and finds the user." }, { title: "Query", text: "It asks the database for that user's rows." }, { title: "Reply", text: "The rows go back as JSON." }] },
      ],
    }),
  },
  {
    id: "study",
    title: "Study set",
    about: "Tabs with a quiz, flashcards and a fill-in.",
    source: j({
      type: "tabs",
      tabs: [
        { title: "Quiz", children: [{ type: "quiz", questions: [{ q: "Which is O(log n)?", options: ["Linear search", "Binary search", "Bubble sort"], answer: 1, why: "It halves the range every step." }, { q: "Which are sorting algorithms?", options: ["Merge sort", "Hash map", "Quick sort"], answer: [0, 2] }] }] },
        { title: "Cards", children: [{ type: "flashcards", cards: [{ front: "HTTP 404", back: "Not found" }, { front: "HTTP 500", back: "Server error" }, { front: "HTTP 301", back: "Moved permanently" }] }] },
        { title: "Fill", children: [{ type: "fill", text: "A ___ stores key and value pairs; a ___ keeps order.", blanks: [["hash map", "dictionary", "map"], ["list", "array"]] }] },
      ],
    }),
  },
  {
    id: "computer",
    title: "This computer",
    about: "Live system readings (made up in the playground, real in chat).",
    source: j({ type: "vstack", children: [{ type: "system_monitor", view: "overview" }, { type: "system_monitor", view: "processes", count: 5 }] }),
  },
  {
    id: "dev",
    title: "Debugging a failure",
    about: "Test results, a trace and a diff together.",
    source: j({
      type: "vstack",
      children: [
        { type: "tests", cases: [{ name: "parses a block", status: "pass", ms: 3 }, { name: "rejects deep nesting", status: "fail", error: "expected an error, got a tree of depth 11" }, { name: "keeps ids stable", status: "pass", ms: 1 }] },
        { type: "trace", error: "RangeError", message: "Maximum call stack size exceeded", frames: [{ fn: "walk", file: "src/parse.ts", line: 41, app: true }, { fn: "walk", file: "src/parse.ts", line: 44, app: true }, { fn: "map", file: "node_modules/lib/index.js", line: 9 }] },
        { type: "diff", title: "parse.ts", old: "function walk(n) {\n  return n.children.map(walk);\n}", new: "function walk(n, depth = 0) {\n  if (depth > 8) throw new Error('too deep');\n  return n.children.map((c) => walk(c, depth + 1));\n}" },
      ],
    }),
  },
  {
    id: "week",
    title: "Week plan",
    about: "A checklist, a kanban board and a habit grid.",
    source: j({
      type: "vstack",
      children: [
        { type: "checklist", items: ["Book the venue", { text: "Send invites", done: true }, "Order food"] },
        { type: "kanban", columns: [{ name: "To do", cards: ["Slides", "Budget"] }, { name: "Doing", cards: ["Speaker list"] }, { name: "Done", cards: ["Date"] }] },
        { type: "habits", habits: ["Walk", "Read", "Write"], days: 7 },
      ],
    }),
  },
];
