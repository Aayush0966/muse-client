# Controls

Each control keeps its value in state under its `id` (or `bind`). All take `label`, `hint`, `disabled`.

- `slider` — `min`, `max`, `step`, `value`, `unit`, `prefix`, `places`.
- `range` — two handles; value is `[low, high]`. `low`, `high`, `min`, `max`.
- `number` — `value`, `min`, `max`, `step`. `input` — text, `placeholder`, `max` length. `search`, `date` (YYYY-MM-DD), `time` (HH:MM).
- `checkbox`, `toggle` — boolean `value`.
- `radio`, `select`, `segmented` — `options:["a","b"]` or `[{"label":"A","value":1}]`, `value`.
- `multiselect` — chips; value is a list.
- `button` — `label`, `kind` default|primary|quiet|danger, `do`/`on.click`. `buttons` — `items` as options; emits `click` {value}.
- `form` — children are controls; `submit` label; emits `submit` {values}; `reset`.
- `reset` — a button that restores the widget's starting values.

Events: `change` {value} for value controls; `submit` {values} for forms; `click`. Use `{"set":"k","to":"{{ value }}"}` to copy an event's value.

A control with no `id` still works but nothing can read it, so give an `id` to every control the rest of the block uses. Ids are letters, digits and `_`, starting with a letter.
