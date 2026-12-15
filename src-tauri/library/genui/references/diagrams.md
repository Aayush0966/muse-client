# Diagrams and explainers

`diagram` — `kind`: flow | process | arch | tree | mindmap | network | er | sequence. Pan, zoom, fit, full screen, click a node for its `detail`. At most 120 nodes.

- Nodes: `nodes:[{"id":"a","label":"Client","detail":"shown on click","shape":"box|round|diamond|db|circle","group":"backend"}]`. A bare string works too.
- Edges: `edges:[["a","b","label"]]` or `[{"from","to","label","dashed"}]`. Unknown ids become nodes.
- `chain:["Start","Check?","Done"]` — a straight path in one go. A label ending in `?` is a decision.
- `tree`/`mindmap`: `root:{"label":"Root","children":[{"label":"A","children":[…]}]}`.
- `er`: nodes with `fields:["id","name"]`.
- `sequence`: `actors:["Browser","Server"]`, `messages:[["Browser","Server","GET /"],["Server","Browser","200","reply"]]`.
- `dir`: down | right. `height`. Emits `select` {id}.

`timeline` — `events:[{"date","label","detail?","status?":"done|doing|todo"}]`.
`steps` — `steps:[{"title","text","code?"}]`; back/next/play. For "walk me through".
`algo` — `algorithm`: bubble | insertion | selection | quick | merge | binary; `data` (numbers), `target` (binary); play, step, back.
`svg` — `width`, `height`, `shapes:[{"shape":"circle","cx":60,"cy":60,"r":"{{ r }}","fill":"accent"}]`. Shapes: rect(x,y,w,h,r), circle, ellipse, line, polyline/polygon(points), path(d), text(x,y,text,size,anchor). Colours: accent, good, bad, wait, soft, faint, line, text, c1–c6, none, or #hex. Numbers may be `{{ }}`, so sliders drive the drawing.
