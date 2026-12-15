// Rich media. Pictures, video, audio and PDFs from the web are never fetched
// by themselves: each sits behind a "Load" button (the app does not reach the
// network on its own). Files Muse made on its own computer are `sandbox://`
// paths, loaded through the chat's own file reader.
import "../styles/base.css";
import "../styles/diagrams.css";
import "../styles/media.css";
import { webUrl } from "../actions/permissions";
import { define } from "../core/registry";
import { arr, bool, en, num as nump, str } from "../core/schemas";
import type { Ctx } from "../core/types";
import { button, clamp, h } from "../render/dom";
import { bound } from "./shared";

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

type Source = { kind: "web"; url: string } | { kind: "file"; path: string } | { kind: "data"; url: string };

function source(raw: unknown): Source | null {
  if (typeof raw !== "string") return null;
  if (raw.startsWith("sandbox://")) return { kind: "file", path: raw };
  // Only embedded raster pictures; other data: URLs are not media we trust.
  if (/^data:image\/(png|jpeg|gif|webp);base64,[A-Za-z0-9+/=]+$/.test(raw) && raw.length < 600_000) return { kind: "data", url: raw };
  const url = webUrl(raw);
  return url ? { kind: "web", url } : null;
}

/** Resolve a source to something an element can use, after a click when it is remote. */
function resolveSource(ctx: Ctx, src: Source, into: HTMLElement, make: (url: string) => HTMLElement, label: string): void {
  const go = async () => {
    into.replaceChildren(h("span", "gu-hint", "Loading…"));
    try {
      const url = src.kind === "file" ? await (ctx.host.loadFile ?? (() => Promise.reject(new Error("files are not available here"))))(src.path) : src.url;
      into.replaceChildren(make(url));
      ctx.widget.resized();
    } catch (e) {
      into.replaceChildren(h("span", "gu-error", `Could not load: ${String(e instanceof Error ? e.message : e).slice(0, 120)}`), button("Try again", "gu-tool", () => void go()));
    }
  };
  if (src.kind === "web") {
    const host = new URL(src.url).host;
    into.replaceChildren(h("span", "gu-hint", `${label} from ${host}`), button("Load", "gu-btn", () => void go(), { "data-kind": "primary" }));
  } else void go();
}


/** The app's content policy lets video and audio play only from files, so a web one opens as a tab. */
function openInstead(ctx: Ctx, url: string) {
  ctx.el.append(button(`Open ${new URL(url).host} in a tab`, "gu-btn", (e) => e.isTrusted && ctx.host.open(url), { "data-kind": "primary" }));
}

const alt = (v: unknown, d: string) => String(v ?? d).slice(0, 200);

function img(url: string, text: string): HTMLImageElement {
  const i = h("img", "gu-img", undefined, { alt: text, loading: "lazy", decoding: "async", referrerpolicy: "no-referrer" });
  i.src = url;
  return i;
}

export const defs = [
  define({
    type: "gallery",
    binds: true,
    events: ["select"],
    props: { images: arr(), cols: nump(3, 1, 5), title: str("", 160), ratio: en(["square", "wide", "natural"]) },
    example: { type: "gallery", images: [{ src: "sandbox://work/shot1.png", caption: "Before" }, { src: "sandbox://work/shot2.png", caption: "After" }] },
    render(ctx) {
      ctx.el.classList.add("gu-gallery");
      const open = bound<number | null>(ctx, null);
      const grid = h("div", "gu-gal-grid");
      const big = h("div", "gu-gal-big");
      ctx.el.append(grid, big);
      const list = () => ctx.p<unknown[]>("images").slice(0, 24).map((x) => (isObj(x) ? { src: source(x.src ?? x.url), cap: alt(x.caption ?? x.alt, ""), alt: alt(x.alt ?? x.caption, "Picture") } : { src: source(x), cap: "", alt: "Picture" }));
      ctx.effect(() => {
        const items = list();
        grid.style.setProperty("--cols", String(ctx.p<number>("cols")));
        grid.dataset.ratio = ctx.p<string>("ratio");
        grid.replaceChildren(...items.map((it, i) => {
          const cell = h("figure", "gu-gal-cell");
          const slot = h("div", "gu-media-slot");
          if (it.src) resolveSource(ctx, it.src, slot, (u) => {
            const b = button("", "gu-gal-open", () => {
              ctx.set(ctx.key, open() === i ? null : i);
              ctx.emit("select", { index: i, caption: it.cap });
            }, { "aria-label": `Enlarge: ${it.alt}` });
            b.append(img(u, it.alt));
            return b;
          }, "Picture");
          else slot.append(h("span", "gu-hint", "Not a supported picture source."));
          cell.append(slot);
          if (it.cap) cell.append(h("figcaption", "gu-hint", it.cap));
          return cell;
        }));
        const at = open();
        big.hidden = at === null || !items[at as number];
        big.replaceChildren();
        const cur = at === null ? null : items[at as number];
        if (cur?.src) {
          const slot = h("div", "gu-media-slot");
          resolveSource(ctx, cur.src, slot, (u) => img(u, cur.alt), "Picture");
          big.append(slot, button("Close", "gu-tool", () => ctx.set(ctx.key, null)));
        }
      });
    },
  }),
  define({
    type: "imgcompare",
    binds: true,
    props: { before: str("", 800), after: str("", 800), labels: arr(["Before", "After"]), start: nump(50, 0, 100), alt: str("", 200) },
    example: { type: "imgcompare", before: "sandbox://work/a.png", after: "sandbox://work/b.png" },
    render(ctx) {
      ctx.el.classList.add("gu-cmp");
      const pos = bound(ctx, ctx.p<number>("start"));
      const stage = h("div", "gu-cmp-stage");
      const range = h("input", "gu-range gu-cmp-range", undefined, { type: "range", min: "0", max: "100", "aria-label": "Reveal after" });
      ctx.el.append(stage, range);
      const a = source(ctx.p("before"));
      const b = source(ctx.p("after"));
      const urls: (string | null)[] = [null, null];
      const [l0, l1] = ctx.p<unknown[]>("labels").map(String);
      const paint = () => {
        stage.replaceChildren();
        if (urls[0] && urls[1]) {
          const under = img(urls[1], ctx.p<string>("alt") || l1 || "After");
          const over = img(urls[0], ctx.p<string>("alt") || l0 || "Before");
          over.classList.add("gu-cmp-over");
          stage.append(under, over, h("span", "gu-cmp-tag gu-cmp-l", l0 ?? "Before"), h("span", "gu-cmp-tag gu-cmp-r", l1 ?? "After"));
          const s = clamp(Number(pos()), 0, 100);
          over.style.clipPath = `inset(0 ${100 - s}% 0 0)`;
        }
      };
      if (!a || !b) return void stage.append(h("span", "gu-hint", "Needs two pictures."));
      const slotFor = (src: Source, i: number) => {
        const slot = h("div", "gu-media-slot");
        resolveSource(ctx, src, slot, (u) => ((urls[i] = u), paint(), h("span")), i ? "After picture" : "Before picture");
        return slot;
      };
      const row = h("div", "gu-media-pair");
      row.append(slotFor(a, 0), slotFor(b, 1));
      ctx.el.prepend(row);
      range.addEventListener("input", () => ctx.set(ctx.key, Number(range.value)));
      ctx.effect(() => {
        range.value = String(pos());
        row.hidden = !!(urls[0] && urls[1]);
        paint();
      });
    },
  }),
  define({
    type: "zoom",
    props: { src: str("", 800), alt: str("", 200), max: nump(4, 1.5, 8) },
    example: { type: "zoom", src: "sandbox://work/diagram.png", alt: "Architecture" },
    render(ctx) {
      ctx.el.classList.add("gu-zoom");
      const src = source(ctx.p("src"));
      if (!src) return void ctx.el.append(h("span", "gu-hint", "Not a supported picture source."));
      const slot = h("div", "gu-media-slot");
      ctx.el.append(slot);
      resolveSource(ctx, src, slot, (u) => {
        const box = h("div", "gu-zoom-box", undefined, { tabindex: 0, role: "group", "aria-label": "Zoomable picture. Drag to move, plus and minus to zoom." });
        const i = img(u, ctx.p<string>("alt") || "Picture");
        box.append(i);
        let k = 1;
        let x = 0;
        let y = 0;
        const apply = () => (i.style.transform = `translate(${x}px,${y}px) scale(${k})`);
        const zoom = (f: number) => {
          k = clamp(k * f, 1, ctx.p<number>("max"));
          if (k === 1) x = y = 0;
          apply();
        };
        const bar = h("div", "gu-diagram-bar");
        bar.append(button("+", "gu-tool", () => zoom(1.4), { "aria-label": "Zoom in" }), button("−", "gu-tool", () => zoom(1 / 1.4), { "aria-label": "Zoom out" }), button("1×", "gu-tool", () => ((k = 1), (x = y = 0), apply())));
        box.append(bar);
        box.addEventListener("keydown", (e) => (e.key === "+" || e.key === "=" ? zoom(1.4) : e.key === "-" ? zoom(1 / 1.4) : undefined));
        box.addEventListener("pointerdown", (e) => {
          if (k === 1 || (e.target as Element).closest(".gu-diagram-bar")) return;
          box.setPointerCapture(e.pointerId);
          let lx = e.clientX;
          let ly = e.clientY;
          const move = (m: PointerEvent) => {
            x += m.clientX - lx;
            y += m.clientY - ly;
            lx = m.clientX;
            ly = m.clientY;
            apply();
          };
          const up = () => (box.removeEventListener("pointermove", move), box.removeEventListener("pointerup", up));
          box.addEventListener("pointermove", move);
          box.addEventListener("pointerup", up);
        });
        return box;
      }, "Picture");
    },
  }),
  define({
    type: "video",
    props: { src: str("", 800), poster: str("", 800), title: str("", 160), controls: bool(true) },
    example: { type: "video", src: "sandbox://work/demo.mp4", title: "Demo" },
    render(ctx) {
      ctx.el.classList.add("gu-video");
      const src = source(ctx.p("src"));
      if (!src || src.kind === "data") return void ctx.el.append(h("span", "gu-hint", "Not a supported video source."));
      if (src.kind === "web") return openInstead(ctx, src.url);
      const slot = h("div", "gu-media-slot");
      ctx.el.append(slot);
      resolveSource(ctx, src, slot, (u) => {
        const v = h("video", "gu-video-el", undefined, { controls: ctx.p<boolean>("controls"), preload: "metadata", playsinline: true, "aria-label": ctx.p<string>("title") || "Video" });
        v.src = u;
        // Playback stops when the widget scrolls away or the page hides.
        ctx.onVisible(() => !ctx.visible() && v.pause());
        ctx.onCleanup(() => (v.pause(), v.removeAttribute("src"), v.load()));
        return v;
      }, "Video");
    },
  }),
  define({
    type: "audio",
    props: { src: str("", 800), title: str("", 160) },
    example: { type: "audio", src: "sandbox://work/note.mp3", title: "Voice note" },
    render(ctx) {
      ctx.el.classList.add("gu-audio");
      const src = source(ctx.p("src"));
      if (!src || src.kind === "data") return void ctx.el.append(h("span", "gu-hint", "Not a supported audio source."));
      if (src.kind === "web") return openInstead(ctx, src.url);
      const slot = h("div", "gu-media-slot");
      ctx.el.append(slot);
      resolveSource(ctx, src, slot, (u) => {
        const a = h("audio", "gu-audio-el", undefined, { controls: true, preload: "metadata", "aria-label": ctx.p<string>("title") || "Audio" });
        a.src = u;
        ctx.onVisible(() => !ctx.visible() && a.pause());
        ctx.onCleanup(() => (a.pause(), a.removeAttribute("src"), a.load()));
        return a;
      }, "Audio");
    },
  }),
  define({
    type: "file",
    props: { path: str("", 800), name: str("", 160), note: str("", 300) },
    example: { type: "file", path: "sandbox://work/report.pdf", name: "Report" },
    render(ctx) {
      ctx.el.classList.add("gu-file");
      ctx.effect(() => {
        const p = ctx.p<string>("path");
        const ok = p.startsWith("sandbox://") && !!ctx.host.viewFile;
        const row = h("div", "gu-file-row");
        row.append(h("span", "gu-file-name", ctx.p<string>("name") || p.split("/").pop() || "File"));
        if (ctx.p<string>("note")) row.append(h("span", "gu-hint", ctx.p<string>("note")));
        row.append(ok ? button("Open", "gu-btn", (e) => e.isTrusted && ctx.host.viewFile?.(p), { "data-kind": "primary" }) : h("span", "gu-hint", p.startsWith("sandbox://") ? "Open it from the chat." : "Not a file Muse made."));
        ctx.el.replaceChildren(row);
      });
    },
  }),
  define({
    type: "pdf",
    props: { path: str("", 800), name: str("", 160) },
    example: { type: "pdf", path: "sandbox://work/report.pdf" },
    render(ctx) {
      // PDFs open in the app's own viewer, not inside the widget.
      ctx.el.classList.add("gu-file");
      const p = ctx.p<string>("path");
      const row = h("div", "gu-file-row");
      row.append(h("span", "gu-file-name", ctx.p<string>("name") || p.split("/").pop() || "PDF"));
      row.append(p.startsWith("sandbox://") && ctx.host.viewFile ? button("Open PDF", "gu-btn", (e) => e.isTrusted && ctx.host.viewFile?.(p), { "data-kind": "primary" }) : h("span", "gu-hint", "PDFs open only from files Muse made."));
      ctx.el.append(row);
    },
  }),
  define({
    type: "link",
    props: { url: str("", 800), title: str("", 200), note: str("", 300) },
    example: { type: "link", url: "https://example.com/docs", title: "The docs", note: "Setup guide" },
    render(ctx) {
      ctx.el.classList.add("gu-linkcard");
      ctx.effect(() => {
        const url = webUrl(ctx.p<string>("url"));
        const row = h("div", "gu-file-row");
        if (!url) return ctx.el.replaceChildren(h("span", "gu-hint", "Not a valid web link."));
        const u = new URL(url);
        const open = button("", "gu-linkbtn", (e) => e.isTrusted && ctx.host.open(url), { title: url });
        open.append(h("b", "", ctx.p<string>("title") || u.host), h("span", "gu-hint", ctx.p<string>("note") || `${u.host}${u.pathname === "/" ? "" : u.pathname}`.slice(0, 80)));
        row.append(open);
        ctx.el.replaceChildren(row);
      });
    },
  }),
];
