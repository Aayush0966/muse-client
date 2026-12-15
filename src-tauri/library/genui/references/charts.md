# Charts, tables, gauges

`chart` — `variant`: bar | hbar | line | area | pie | donut | scatter | radar | heatmap | histogram. Aliases: a `type` of `bar`, `line`, `pie`… works too.

Data, in any of these forms:
- `data:[["Jan",12],["Feb",18]]` pairs; `data:[1,2,3]` values; `data:[{"label":"A","value":3}]`.
- Several series: `series:[{"name":"2025","data":[1,2,3]},{"name":"2026","data":[2,3,4]}]` with `labels:["Q1","Q2","Q3"]`.
- scatter: `data:[[x,y],…]`. heatmap: `rows:["Mon",…]`, `cols:["9",…]`, `data:[[row,col,value],…]` or a matrix.
- histogram: `data:[numbers]`, `bins`.
- `source` for a data ref.

Props: `title`, `height`, `stack`, `smooth`, `unit`, `prefix`, `legend` auto|show|hide, `center` (text in a donut). Hover shows values; legend entries toggle series; a bar or slice click emits `select` {label,value}. Use a bar for comparing, a line for time, a donut for parts of a whole under 6 slices. Not a pie for 12 slices.

`spark` — `data`, `height`, `color`. A tiny trend. `gauge` — `value`, `min`, `max`, `label`, `unit`, `warn`, `bad`. `stat` — `items:[{"label","value","prefix?","unit?","note?","tone?":"good|bad|wait"}]`, `cols`.

`table` — `columns:["Name","Qty"]` or `[{"key":"n","label":"Name","align":"end"}]`, `rows:[[…]]` or objects, `sortable`, `filter` (a search box), `maxHeight`, `selectable` (emits `select` {row}), `source`. Long tables scroll and draw only visible rows.

`compare` — options side by side: `options:["Plan A","Plan B"]`, `rows:[{"label":"Price","values":[9,14],"better":"low"},{"label":"Support","values":["Email","24/7"]}]`. `better` low|high marks the winner of a number row; `weight` counts it double; `score` shows wins per option. Click a column header to pick it (emits `select`).
