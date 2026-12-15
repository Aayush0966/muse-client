# Generated interfaces (muse-ui)

Muse can answer with a ```` ```muse-ui ```` fenced block of compact JSON. The chat page draws it as a native widget. This file is for people changing the engine; the guide Muse reads is `src-tauri/library/genui/` (the `muse-genui` skill).

Status: written without being built or run. See "Not verified" at the end.

## How it fits

- `src/chat/markdown.ts` finds blocks at Markdown-token level (top level only) and calls a hook; `src/chat/main.ts` passes the hook for assistant messages only, with a `Host` (account, chat, message, what the page offers).
- `src/genui/core` reads and checks a block (`protocol.ts`), lists components (`catalog.ts`), loads families on demand (`registry.ts`).
- `src/genui/expressions` is a small parser and evaluator for `{{ }}` and `derive`. No `eval`, no `new Function`; a fixed function list, step budget.
- `src/genui/state` is the reactive store and its saved copy (Rust, SQLite, per account).
- `src/genui/render` builds the DOM, owns widget life cycle, the ⋯ menu and the HTML sandbox.
- `src/genui/actions` runs the actions a block asks for. Local ones run at once; copy, open, ask, tool and app need a real click and a preview, and tools go through the existing approval prompt (`src-tauri/src/genui/actions.rs`).
- `src/genui/data` is where live data comes from: `system` (Rust readings), `ref:<id>` (a tool result of this chat), `sim:` (playground only). Each result is labelled live, cached, stale, simulated or unavailable.
- `src/genui/components/*.ts` are the families. Styles are in `src/genui/styles/`.
- `src/genui/workspace` and `playground` are React screens of the main interface, loaded lazily.
- `src-tauri/src/genui/` is the Rust side: `metrics.rs`, `store.rs` (state, pins), `refs.rs` (tool results by id), `actions.rs`.

## Add a component

1. Add a line to `src/genui/core/catalog.ts` (family, title, one-line summary; `kids` if it takes `children`, `slots` for panes).
2. In that family's file under `src/genui/components/`, add `define({ type, props, events?, binds?, data?, reach?, example, render(ctx) { … } })` to its `defs` array.
   - `props` use `str/num/bool/en/arr/obj/any` from `core/schemas.ts`; every value is coerced to its spec before `render` sees it.
   - Read props with `ctx.p("name")` inside `ctx.effect(() => …)` so they follow state.
   - A control keeps its value with `bound(ctx, initial)` and `ctx.set(ctx.key, v)`; fire events with `ctx.emit("change", { value })`.
   - Use `ctx.every`, `ctx.onVisible`, `ctx.onCleanup`, `ctx.data` for anything that runs over time; they stop when the widget is off screen or ends.
   - Never set `innerHTML` from a prop. Use `textContent` or DOM helpers (`render/dom.ts`).
3. Add a short section to the matching `src-tauri/library/genui/references/*.md` so Muse knows it exists.
4. It shows up in the playground by itself, using `example`.

To add a new family: add it to `Family` in `core/types.ts`, to `FAMILIES` in `core/registry.ts`, and write `components/<family>.ts` exporting `defs`.

## Add a data source or action

- Source: `data/providers.ts` (`resolve`, `fetchSource`) and, if it needs the app, a command in `src-tauri/src/genui/` listed in `build.rs`, `lib.rs` and the capability files. Keep reads bounded and account-checked (`who()` in `genui/mod.rs`).
- Action: `actions/contracts.ts` (what is accepted) and `actions/dispatcher.ts` (how it runs); anything that changes the computer also needs a case in `src-tauri/src/genui/actions.rs`. Do not add one that skips the approval prompt.

## Limits (in `core/types.ts`)

12 blocks per message, 64 KB per block, 300 nodes, depth 8, 400 items, 60 repeats, 48 KB saved state, 5000 table rows, expression 400 characters and a step budget.

## Not verified

Nothing here was compiled, type-checked, linted, tested or run when it was written. Known assumptions: Linux metrics assume 100 clock ticks per second and 4096-byte pages; tool results kept by reference are cut to 4000 characters and kept in memory for six hours; privileged actions are off in the workspace and playground; "separate view" is the full-screen overlay.
