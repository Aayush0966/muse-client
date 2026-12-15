# Calculators, timers, plots

`calc` — a calculator from a preset, with its inputs, results and chart:

- `preset:"budget"` income and expenses → remaining, savings rate, donut.
- `savings` start, monthly, rate, years → end value, put in, growth, area chart.
- `loan` amount, rate, years → monthly payment, total, interest, balance chart.
- `percent` A% of B, A is what % of B, change.
- `estimator` features × complexity → days, weeks, effort.
- `converter` with `category`: length | mass | volume | speed | data | time | temperature.
- `currency:"$"` prefix, `values:{income:40000}` starting values, `ns` to prefix ids when you use two in one block.
- `custom`: `inputs:[{"id":"a","label":"A","min":0,"max":100,"value":10,"kind":"slider|number|select|segmented|toggle","options":[…]}]`, `outputs:[{"label":"Total","expr":"a*2","prefix":"$","unit":"kg","places":1,"big":true,"tone":"expr"}]`, optional `chart:{type:"chart",…}`, `text`.

`timer` — `seconds`, `label`, `autostart`; emits `done`. `stopwatch` — laps. `pomodoro` — `focus`, `short`, `long`, `every`. They keep time by clock, so a hidden tab stays correct.

`plot` — `expr:"a*sin(x/b)"` (`exprs` for several), `xmin`, `xmax`, `ymin`, `ymax`, `params:[{id,label,min,max,value,step}]` (sliders). Uses the expression functions only.

Expression functions that help here: `pmt(rate%, years, amount)` monthly payment, `grow(start, monthly, rate%, years)`, `growth(...)` and `amortize(rate, years, amount)` as `[year, value]` lists for charts, `pct(a,b)`, `of(p,b)`, `change(a,b)`, `money(x)`, `percent(x)`.
