# Layout and text

Containers take `children`. All have `id?`, `show?`, `each?`.

- `vstack`, `box` — column. `gap` (px).
- `hstack` — row that wraps. `gap`, `align` (start|center|end|stretch), `wrap`, `fill` (children share width).
- `grid` — `cols` (1–6), `fit`:"auto" to fit as many as the width allows.
- `card` — `title`, `subtitle`, children.
- `section` — `title`, children.
- `divider` — `label?`.
- `tabs` — `tabs:[{"title":"A","children":[...]}]`, `initial`. Emits `change` {index}.
- `accordion` — `items:[{"title","children"}]`, `multiple`.
- `expand` — `label`, `open`, children (a "show more").
- `split` — `panes:[{children},{children}]`, `ratio` (15–85).
- `carousel` — `slides:[{children}]`, `loop`.
- `tooltip` — `text`, one child. `popover` — `label`, children. `modal` — `label`, `title`, children.

Content:

- `text` — `text`, `size` md|sm, `align`. `heading` — `text`, `level` 1|2. `md` — `text` (a safe Markdown subset: paragraphs, lists, **bold**, *italic*, `code`, links).
- `metric` — `label`, `value`, `unit`, `prefix`, `note`, `size`, `places`, `tone` neutral|good|bad|wait. The big number.
- `badge` — `text`, `tone`. `avatar` — `name`, `file`, `size`. `callout` — `title`, `text`, `tone`. `progress` — `value`, `max`, `label`, `variant` bar|ring.

Prefer one `hstack` of `metric`s above a chart over a long paragraph. Keep nesting shallow.
