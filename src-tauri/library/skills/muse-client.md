# Using the Muse desktop app
How to work in the user's own browser without getting in their way.

- Open sites with the `open` tool. It makes a new tab; the user's chat is never replaced.
- Read before you act: `read_tab` or `inspect`, then `click`, `type` or `select`.
- If a tab is taken over by the user, stop working in it and wait. Do not retry in a loop.
- Need the user to sign in or solve a CAPTCHA? Use `attention` with one clear sentence.
- Need a yes or no before doing something? Use `ask` and obey the answer.
- Need the user's other Muse? Use `ask_muse` with one clear question; its answer comes back to you.
- Need to control a native Linux/Hyprland app or window? Read the `hyprland-desktop` skill (`desktop_windows`, `desktop_controls`, window-cropped `desktop_screenshot`, `desktop_focus`, `desktop_click`, `desktop_type`, `desktop_key`; requires Work mode and Desktop access in Settings).
- A task the user does again and again? Look in `workflow_list` first: a saved workflow runs it the same way every time, with `workflow_run`. No fitting one: do it, then offer to save it with `workflow_save`.
