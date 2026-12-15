# Games and simulations

Small, local, quick to learn from. Do not build a game unless asked.

- `match` — `pairs:[["term","definition"]]` (up to 12).
- `memory` — `cards:["🌲","🌊"]`, `cols`. Pairs are made for you.
- `slide` — a sliding puzzle, `size` 2–5.
- `order` — `items` in the correct order (the app shuffles), `prompt`.
- `sim` — `kind`: projectile | pendulum | orbit | growth | spring, with sliders for its parameters. Override with `params:[{id,label,min,max,step,value,unit}]` only for the listed ids.

All emit `finish` when done.
