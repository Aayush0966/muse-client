# Learning

Use only when the user wants to learn or practise. They keep their own progress; you do not grade.

- `quiz` — `questions:[{"q","options":["a","b","c"],"answer":1,"why":"…"}]`. `answer` is an index, or a list of indexes for "choose all". `practice:true` marks each answer at once. Shows a score and a review of misses. Emits `finish` {score,total}.
- `flashcards` — `cards:[{"front","back"}]`, `shuffle`. Again / Got it; review the rest.
- `fill` — `text:"The ___ keyword declares a constant."`, `blanks:["const"]` (or `[["const","CONST"]]` for alternatives). Case and spacing ignored.
- `lesson` — `sections:[{"title","text","code?","check?":{"q","options","answer","why"}}]`. A check must be passed to move on.

Keep to 3–8 questions. Put the answer in `why`, not in the question.
