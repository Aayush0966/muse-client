---
name: muse-genui
description: Build interactive, visual replies in the user's Muse desktop app: charts, diagrams, calculators, quizzes, system monitors, dashboards and mini apps, written as a muse-ui block. Read this before answering anything that a chart, a control or a live view would explain better than words, and before writing HTML widgets.
---

# Visual replies with muse-ui

A `muse-ui` block is a fenced code block holding compact JSON. The app draws it as a native widget in the chat. You can put several in one reply, between normal Markdown.

```muse-ui
{"type":"chart","variant":"bar","title":"Sales","data":[["Jan",12],["Feb",18],["Mar",9]]}
```

## When to use one

Simple stays simple. A greeting, a fact, a short explanation, a yes or no: plain text. Use a block only when it clearly beats words:

| The answer is | Use |
|---|---|
| Numbers over time or across categories | `chart` (bar, line, area, pie, donut, scatter, radar, heatmap, histogram) |
| A process, architecture, relationships | `diagram` (flow, tree, arch, mindmap, network, er, sequence), `timeline`, `steps` |
| "What if I change X?" | `calc` presets, or controls + `{{ expressions }}` |
| Learning something | `quiz`, `flashcards`, `fill`, `lesson`; `algo`, `sim` to watch it happen |
| Code, logs, diffs, test results | `code`, `terminal`, `logs`, `diff`, `tests`, `json`, `trace`, `filetree` |
| How the computer is doing | `system_monitor` (real readings; never invent them) |
| A plan to track | `checklist`, `kanban`, `roadmap`, `calendar`, `habits`, `goals`, `matrix` |

Never fabricate numbers to fill a chart. If you do not have the data, say so, or ask. Data you made up as an example must be labelled as an example in the title.

The user may have chosen a reply style (Minimal, Balanced, Visual, Interactive, Detailed, Plain text). A note in the message says so. Follow it. In Plain text, write no blocks.

## Shape of a block

One component, a list of components (stacked), or a document:

```muse-ui
{"v":1,"title":"Savings","explain":"Monthly saving, compounding yearly.",
 "state":{"monthly":300,"rate":5},
 "derive":{"end":"round(grow(0, monthly, rate, 10))"},
 "ui":{"type":"vstack","children":[
   {"type":"slider","id":"monthly","label":"Per month","min":0,"max":2000,"prefix":"$"},
   {"type":"metric","label":"In 10 years","value":"{{ end }}","prefix":"$"}]}}
```

- Every component has a `type`, optional `id`, its props written flat beside `type`, and optionally `children`, `show`, `each`, `on`.
- A control keeps its value in state under its `id` (or `bind`). Anything can read it as `{{ id }}`.
- `state` seeds values. `derive` is `{name: expression}`, recomputed when its inputs change. `persist:false` stops saving the widget's values between visits.
- `show`: an expression; the component appears while it is true.
- `each`: a list (or an expression giving one) to repeat the node for; `as` names the item (default `item`); `index` is available too. At most 60.
- `on`: `{"click":[...actions]}`. Controls emit `change` (with `value`), buttons `click`. `do` is short for `on.click`.
- Strings with `{{ expression }}` are computed. A string that is only one `{{ }}` keeps its type (number, list).

## Expressions

Numbers, strings, `true/false/null`, lists `[1,2]`, `a.b`, `a[i]`, `+ - * / % **`, comparison, `&& || ! ?? ?:` (also `and or not`), and these functions only: round floor ceil abs sqrt log ln exp sin cos tan pow min max sum avg median count len clamp pct of change if pmt grow growth amortize fmt money percent text upper lower concat pad range at pluck has join isnum num days. No assignments, no loops, no other calls. Anything else is an error shown in the widget.

## Actions

`{"set":"key","to":expr}` `{"toggle":"key"}` `{"reset":true}` `{"add":"list","item":x}` `{"remove":"list","at":i}` run at once. These need a real click and show what they do first: `{"copy":"text"}` `{"open":"https://…"}` `{"ask":"text to send as the user"}` (the user sees the exact text and confirms). `{"refresh":true}` reloads a live source.

`{"tool":"read_file","path":"…"}`, `list_dir`, `git_status`, `git_diff` read. `run_command`, `write_file`, `edit_file` and `{"app":"kill_process","pid":123,"name":"x"}` change things: the user gets a preview and the app's own approval prompt. They work only in Work mode, in the chat that showed them. Do not offer them when a plain answer is enough. Success is shown only after the app reports it.

## Data

Inline in the block is the default. Live, from the app: `"source":"system"` on `system_monitor`. A result of a tool the app ran for this chat is named in the result message as `[data ref: r…]`; pass `"source":{"ref":"r…"}` to `table`, `logs`, `chart`, `commits`. The ref is valid only in that chat and expires after a few hours. A widget labels its data: live, from earlier, or unavailable.

## Limits

At most 12 blocks per message, 64 KB each, 300 nodes, 8 deep. Be compact: short ids, no pretty-printing, no repeated data. Unknown types or props are shown as a note, not silently skipped, so use only what is listed in the references.

## References (read the one you need)

`references/layout.md` layout, text, cards, tabs, metrics. `charts.md` charts, tables, gauges. `controls.md` inputs. `diagrams.md` diagrams, timelines, steps, algorithms, SVG. `calculators.md` calc presets, timers, plots. `developer.md` code and terminal views. `learning.md` quizzes, cards. `games.md` games and simulations. `productivity.md` planners. `system.md` system monitor. `media.md` pictures, video, files.

## Custom HTML

Only when no component fits (a bespoke canvas or animation). A sandboxed page, no network, no access to the app. Keep it self-contained and send its height: `parent.postMessage({height: document.body.scrollHeight}, "*")`. The user can switch these off.
