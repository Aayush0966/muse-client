// A PDF drawn in the page (WebKitGTK has no viewer of its own). Loaded only
// when one is opened. Only pages near the screen keep a canvas, so a long
// report costs no more memory than a short one.
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
import { el } from "./markdown";

/** More pages than this are left to another program. */
const MOST_PAGES = 600;

export type Pdf = {
  node: HTMLElement;
  pages: number;
  zoom: (step: number) => void;
  fit: () => void;
  goTo: (page: number) => void;
  extractText: (pageNumber?: number) => Promise<string>;
  close: () => void;
};

async function readPageText(document_: { getPage: (n: number) => Promise<{ getTextContent: () => Promise<{ items: unknown[] }> }> }, pageNumber: number): Promise<string> {
  const page = await document_.getPage(pageNumber);
  const content = await page.getTextContent();
  const lines: string[] = [];
  let line = "";
  for (const item of content.items as Array<{ str?: string; hasEOL?: boolean }>) {
    if (typeof item.str !== "string") continue;
    line += item.str;
    if (item.hasEOL) {
      lines.push(line.trimEnd());
      line = "";
    } else if (item.str && !item.str.endsWith(" ")) {
      line += " ";
    }
  }
  if (line.trim()) lines.push(line.trimEnd());
  return lines.join("\n");
}

export async function extractPdfText(bytes: ArrayBuffer): Promise<string> {
  const pdfjs = await import("pdfjs-dist/legacy/build/pdf.mjs");
  pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;
  const task = pdfjs.getDocument({ data: new Uint8Array(bytes), useWasm: false });
  try {
    const document_ = await task.promise;
    const total = Math.min(document_.numPages, MOST_PAGES);
    const parts: string[] = [];
    for (let i = 1; i <= total; i++) {
      const text = await readPageText(document_, i);
      if (text) parts.push(text);
    }
    return parts.join("\n\n");
  } finally {
    void task.destroy();
  }
}

export async function openPdf(bytes: ArrayBuffer, scroller: HTMLElement, at: (page: number) => void): Promise<Pdf> {
  const pdfjs = await import("pdfjs-dist/legacy/build/pdf.mjs");
  pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;
  // No WebAssembly: the page's security rules do not allow compiling it.
  const task = pdfjs.getDocument({ data: new Uint8Array(bytes), useWasm: false });
  const document_ = await task.promise;
  const count = Math.min(document_.numPages, MOST_PAGES);
  const node = el("div", "pdf");
  const sheets: HTMLElement[] = [];
  const shown = new Set<number>();
  const first = (await document_.getPage(1)).getViewport({ scale: 1 });
  let scale = 1;
  let factor = 1;
  /** Bumped on every zoom, so a slow drawing of the old size is dropped. */
  let generation = 0;
  let closed = false;

  const fit = () => {
    const room = Math.max(240, scroller.clientWidth - 36);
    scale = Math.min(room / first.width, 1.6) * factor;
  };

  async function draw(index: number) {
    const sheet = sheets[index];
    const mine = generation;
    if (closed || sheet.dataset.drawn === String(mine)) return;
    sheet.dataset.drawn = String(mine);
    const page = await document_.getPage(index + 1);
    const viewport = page.getViewport({ scale });
    const dense = Math.min(window.devicePixelRatio || 1, 2);
    const canvas = el("canvas");
    canvas.width = Math.floor(viewport.width * dense);
    canvas.height = Math.floor(viewport.height * dense);
    sheet.style.width = `${viewport.width}px`;
    sheet.style.height = `${viewport.height}px`;
    sheet.style.setProperty("--total-scale-factor", String(scale));
    await page.render({ canvas, viewport, transform: [dense, 0, 0, dense, 0, 0] }).promise;
    if (closed || mine !== generation || !shown.has(index)) return;
    const words = el("div", "textLayer");
    sheet.replaceChildren(canvas, words);
    await new pdfjs.TextLayer({ textContentSource: await page.getTextContent(), container: words, viewport }).render();
  }

  const clear = (index: number) => {
    sheets[index].replaceChildren();
    delete sheets[index].dataset.drawn;
  };

  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        const index = Number((entry.target as HTMLElement).dataset.index);
        if (entry.isIntersecting) {
          shown.add(index);
          draw(index).catch(() => sheets[index].replaceChildren(el("p", "note", "This page could not be drawn.")));
        } else {
          shown.delete(index);
          clear(index);
        }
      }
      if (shown.size) at(Math.min(...shown) + 1);
    },
    { root: scroller, rootMargin: "200px" },
  );

  function size() {
    for (const sheet of sheets) {
      sheet.style.width = `${first.width * scale}px`;
      sheet.style.height = `${first.height * scale}px`;
    }
  }

  fit();
  for (let i = 0; i < count; i++) {
    const sheet = el("div", "sheet");
    sheet.dataset.index = String(i);
    sheets.push(sheet);
    node.append(sheet);
  }
  size();
  // Observed once they are on screen, or nothing would count as near.
  requestAnimationFrame(() => sheets.forEach((s) => observer.observe(s)));

  function rerender() {
    generation++;
    fit();
    sheets.forEach((_, i) => clear(i));
    size();
    for (const i of shown) void draw(i).catch(() => {});
  }

  return {
    node,
    pages: document_.numPages,
    zoom(step) {
      factor = Math.min(3, Math.max(0.5, factor * step));
      rerender();
    },
    fit() {
      factor = 1;
      rerender();
    },
    goTo(page) {
      const idx = Math.max(0, Math.min(sheets.length - 1, page - 1));
      sheets[idx]?.scrollIntoView({ behavior: "smooth", block: "start" });
    },
    async extractText(pageNumber) {
      if (pageNumber !== undefined) return readPageText(document_, pageNumber);
      const parts: string[] = [];
      for (let i = 1; i <= count; i++) {
        const text = await readPageText(document_, i);
        if (text) parts.push(text);
      }
      return parts.join("\n\n");
    },
    close() {
      closed = true;
      observer.disconnect();
      void task.destroy();
    },
  };
}
