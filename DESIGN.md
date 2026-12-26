# Muse client design

Direction chosen by the owner: **gemstones**. Dark only. No blue, purple,
yellow, orange or brown anywhere, including in artwork.

> A calm, precious desk for one person and their Muses: dark glass over
> polished stone, several colours blended rather than one accent.

## Decisions, each with its reason

| Decision | Reason |
|---|---|
| Three themes: Tourmaline (rose, pearl, green; the default), Ruby (ruby, blush, pearl), Jade (emerald, mint, a touch of pink) | Each blends several colours. A theme also brings its artwork and fonts, so choosing one changes the whole character. |
| Dark glass surfaces over one background for the whole window | The bar, the chat and every screen read as one piece. The chat paints the same background, moved up by the bar's height, so there is no seam. |
| Artwork at full strength on Now, new tabs and the theme picker only | Those are places to arrive at. Where you read or work, only a soft glow of it remains. |
| A gem stands for each Muse until it has a picture | You recognise a shape faster than a letter. |
| The pearl gradient is the main action, or something that needs you, and nothing else | The brightest thing on the screen is always the next thing to do. |
| A display font per theme for headings and names, a plain one for everything else | Elegance where there is room for it, legibility where you work. |
| One bar, 64 px, across the window, with no tabs in it | Screens and Muses are always in the same place. |
| A page opens beside the chat, only when you click it in Activity | What Muse reads is its business until you want to look. Then you see it next to the conversation. |
| One request, one turn: name once, work folded into one line, then the answer | The answer is what you came for. The steps are there when you ask for them. |
| Settings shows one section at a time | Each choice is found by its name, not by scrolling. |
| Now is the first screen | It answers the first question: what needs me, what is running, what is done. Each part is live or something you can start: no filler, and nothing that only decorates. |
| The top bar holds what is used every day; Skills and Meetings are in Settings | You set those up now and then. A meeting gets its own place in the bar while there is one. |
| A question is asked in one place: the pill if it began there, else the app in use, else the pill, else a notification | The same question twice is work for you. It moves when you do. |
| A request for permission shows in its chat, and on Now with all the others. On any other screen the top bar names it and leads there | You can answer where you are, or answer everything in one place, and you always see what you say yes to. |
| Every permission card has the same order: allow once, don't allow, then anything wider, quieter | The safe habit works everywhere. Only the one-time answers have keys, and a key does nothing until the card has been up for a moment, so typing never approves. |
| A workflow is a winding path, and the Muse's gem travels it | You see where it is, where it has been and what is left without reading a log. The path is drawn from the steps themselves, and folds so that all of it is on screen. |
| A workflow's question opens at the step that asks it | The step before and the step after say what the yes is for. |
| Text size zooms the whole interface; Compact only takes away space | Text that grows inside fixed boxes breaks layouts. Websites keep their own size. |
| Blur behind glass on the Now screen only | It is costly to draw while a chat scrolls. |
| Motion: 160 ms answers to an action, a line that sweeps briefly when a Muse starts working and stays lit until it stops, and the gem moving on when a workflow does. With reduced motion it steps instead | Motion answers an action or reports a real state. |

## Tokens

`src/tokens.css` is the only place colours, radii and fonts are defined. A theme
is a `[data-theme]` block that works on any element, which is how Settings
previews each one in its own look. `src/theme.ts` names the themes, `src/art/`
holds their artwork and `src/fonts.ts` loads their fonts. Text is checked
against the surfaces and artwork it sits on (WCAG AA).
