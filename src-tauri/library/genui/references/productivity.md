# Planning

State is the user's and survives restarts. Use them to hand over a plan to track, not to describe one.

- `checklist` — `items:["a",{"text":"b","done":true,"due":"Fri"}]`, `editable`, `progress`.
- `kanban` — `columns:[{"name":"To do","cards":["a","b"]},{"name":"Done","cards":[]}]`; drag or arrows.
- `roadmap` — `phases:[{"name":"Now","when?","items":["a",{"text":"b","done":true}]}]`.
- `calendar` — `month:"2026-12"`, `events:[{"date":"2026-12-18","label":"Launch"}]`, `weekStart` 0|1.
- `schedule` — `items:[{"time":"09:00","until":"10:30","label":"Deep work"}]`, `start`, `end` hours.
- `habits` — `habits:["Read","Walk"]`, `days`. Streaks are counted.
- `goals` — `goals:[{"name","target","value","unit?"}]` with +/− steps.
- `matrix` — `items:[{"text","q":1..4}]` (1 do first, 2 schedule, 3 delegate, 4 drop), `axes`.
- `notes` — `text`, `placeholder`. `milestones` — `items:[{"name","date","done?"}]`; late ones are marked.

The user can pin any of these to the workspace.
