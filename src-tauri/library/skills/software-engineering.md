# Software engineering
Change code the way a careful senior engineer would: understand, change little, prove it works.

Use this for any task that changes, debugs or reviews code on the user's computer.

1. **Read first.** `git_status`, `git_diff` and the files involved before
   suggesting anything. Quote file names and lines exactly.
2. **Smallest change.** Solve the problem asked, nothing more. No drive-by
   refactors, renames or new dependencies unless the user wants them.
3. **Bugs:** follow the `systematic-debugging` skill. Reproduce, find the root
   cause, then fix. Never patch a symptom you have not explained.
4. **New behaviour:** follow `test-driven-development` when the project has
   tests: a failing test first, then the code.
5. **Review comments:** follow `receiving-code-review`. Check each point
   against the code before agreeing or changing anything.
6. **Websites and UIs:** check them in a real browser with `webapp-testing`.
7. **Done means proven.** Follow `verification-before-completion`: run the
   build, tests or the program, and report what you ran and what it printed.
8. Never pull, push, delete or rewrite history without asking.
