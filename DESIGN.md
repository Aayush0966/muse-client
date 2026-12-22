# Muse client design

Direction chosen by the owner: **dark studio**. Filtered with
[anti-slop](https://github.com/miqdadbadjuber/anti-slop) (`antislop-ui`).

> A desktop control room for one person running two Muses, in a dark studio
> language. Dials: ENERGY 2 / RHYTHM 2 / MOTION 1.

## Decisions, each with its reason

| Decision | Reason |
|---|---|
| Dark by default, light themes on request | It sits all day beside editors and terminals; a bright window next to them tires the eyes. Ivory and Paper are for bright rooms. |
| Three surface levels (canvas, panel, raised) and a fourth for dialogs | Depth says what is background, what is content and what you can act on, without shadows everywhere. |
| One colour per Muse, nowhere else a brand accent | Colour answers one question: whose is this? Light themes use a darker cut of the same six, so names and status stay readable. |
| Amber means "needs you" and nothing else | The one thing worth interrupting for must not be confused with an identity colour. |
| Newsreader for headings and Muse names, Figtree for everything else | A Muse is someone you talk to, so its name is set like a name; controls stay plain and legible. |
| Radii: 6 small controls, 9 controls, 12 containers, 18 composer and dialogs | Shape grows with the size of the thing; nothing is a pill by default. |
| One bar, 48 px, across the window; only page tabs add an address bar | A chat has nowhere to go back to, and its name belongs on screen once beside the sidebar, not twice. |
| A request for permission shows in one place: its chat when that is on screen, else the sidebar | Two cards for one question make you wonder whether it is one question. |
| Every permission card has the same order: allow once, don't allow, then anything wider, quieter | The safe habit works everywhere. Only the one-time answers have keys, and a key does nothing until the card has been up for a moment, so typing never approves. |
| Text size zooms the whole interface; Compact only takes away space | Text that grows inside fixed boxes breaks layouts. Websites keep their own size. |
| Shadow only on the composer and dialogs | Those two float above content. |
| Motion: 140 ms colour and position changes, plus a line that sweeps briefly when a Muse starts working and stays lit until it stops | Motion answers an action or reports a real state. |

## Identity motif: the thread

A Muse's colour runs as one thread through everything that belongs to it: its
monogram, the line along the top of its pane, your own messages to it, its send
button, and the line that moves while it works.

## Tokens

`src/tokens.css` is the only place colours, radii and fonts are defined
(`public/newtab.html` repeats a few, as it is served on its own).
"Match system" picks Studio or Paper (`src/theme.ts`).
Text colours are checked against every surface they sit on (WCAG AA).
