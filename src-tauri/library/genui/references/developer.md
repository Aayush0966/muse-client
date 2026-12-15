# Developer views

They show output you already have. None runs anything.

- `code` — `code`, `lang`, `title`, `editable`, `preview` html|markdown, `lines`, `height`. Copy button; highlighted.
- `terminal` — `text` (ANSI colours kept), `command`, `exit`, `title`. Use for command output.
- `logs` — `lines` (list or text) or `source` (data ref). Level filters, search, virtualised for thousands of lines. `follow`, `height`.
- `diff` — `old` + `new` texts, or a unified `patch`. `split`, `context`, `title`.
- `filetree` — `paths:["src/a.ts","src/b/c.ts"]` or `tree`, `status:{"src/a.ts":"modified|added|deleted"}`. Emits `select` {path}.
- `json` — `data` or `text`. Collapsible, click a value to copy.
- `http` — `method`, `url`, `headers`, `body`, `response:{status,ms,headers,body}`. Copy as curl. A preview; nothing is sent.
- `tests` — `cases:[{"name","status":"pass|fail|skip","ms?","error?"}]` or counts.
- `deploy` — `stages:[{"name","status":"done|running|failed|pending","ms?"}]`, `env`, `version`, `url`.
- `gitgraph` — `commits:[{"id","msg","branch","parents":["id"]}]`, newest first. `commits` — a list: `[{"hash","msg","author","date"}]`.
- `deps` — `tree:{"name","version","children":[…]}`.
- `trace` — `error`, `message`, `frames:[{"fn","file","line","app?":true}]`; library frames fold.

With a tool result: the result message names `[data ref: r…]`; use `"source":{"ref":"r…"}` on `logs` or `commits`.
