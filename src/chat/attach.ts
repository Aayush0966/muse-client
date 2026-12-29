// Files going out with a message: picked, dropped or pasted. The page sends
// their bytes, never a path, so it cannot reach files the user did not give.
import { invoke } from "@tauri-apps/api/core";
import { el } from "./markdown";

export type Attachment = {
  name: string;
  mime: string;
  size: number;
  /** For a picture, to show it before and while sending. */
  preview: string | null;
  data: string;
};

const MOST_FILES = 10;
const MOST_BYTES = 50 * 1024 * 1024;
/** A bigger picture is scaled down: Muse sees no more in it. */
const BIG_PICTURE = 5 * 1024 * 1024;
const LONGEST_SIDE = 2560;
const SCALABLE = new Set(["image/png", "image/jpeg", "image/webp", "image/bmp"]);

export const size = (n: number | null) =>
  n === null ? "" : n < 1024 * 1024 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1048576).toFixed(1)} MB`;

const base64 = (blob: Blob) =>
  new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",", 2)[1] ?? "");
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });

async function smaller(file: File): Promise<File> {
  if (file.size <= BIG_PICTURE || !SCALABLE.has(file.type)) return file;
  const image = await createImageBitmap(file);
  const ratio = Math.min(1, LONGEST_SIDE / Math.max(image.width, image.height));
  const canvas = el("canvas");
  canvas.width = Math.round(image.width * ratio);
  canvas.height = Math.round(image.height * ratio);
  const context = canvas.getContext("2d")!;
  // JPEG has no transparency; without this it would turn black.
  context.fillStyle = "#fff";
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
  image.close();
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.9));
  if (!blob || blob.size >= file.size) return file;
  return new File([blob], file.name.replace(/\.\w+$/, "") + ".jpg", { type: "image/jpeg" });
}

export function createAttachments(chips: HTMLElement, changed: () => void, problem: (e: unknown) => void) {
  let list: Attachment[] = [];
  /** Still being read. */
  let loading = 0;

  function draw() {
    chips.replaceChildren(
      ...list.map((item) => {
        const chip = el("span", "attached");
        if (item.preview) {
          const img = el("img");
          img.src = item.preview;
          img.alt = "";
          chip.append(img);
        } else {
          chip.append(el("span", "ext", (item.name.split(".").pop() || "file").slice(0, 4).toUpperCase()));
        }
        const words = el("span", "attached-name");
        words.append(el("b", "", item.name), el("small", "", "Ready · " + size(item.size)));
        const remove = el("button", "", "✕");
        remove.type = "button";
        remove.setAttribute("aria-label", `Remove ${item.name}`);
        remove.addEventListener("click", () => {
          if (item.preview) URL.revokeObjectURL(item.preview);
          list = list.filter((other) => other !== item);
          draw();
        });
        chip.append(words, remove);
        return chip;
      }),
    );
    chips.hidden = !list.length;
    changed();
  }

  async function add(files: Iterable<File>) {
    for (const original of files) {
      if (list.length + loading >= MOST_FILES) {
        problem(`At most ${MOST_FILES} files at once.`);
        break;
      }
      if (original.size === 0) {
        problem(`${original.name} is empty, or is a folder.`);
        continue;
      }
      if (original.size > MOST_BYTES) {
        problem(`${original.name} is larger than 50 MB.`);
        continue;
      }
      loading++;
      changed();
      try {
        const file = await smaller(original).catch(() => original);
        const picture = /^image\/(png|jpeg|gif|webp|bmp)$/.test(file.type);
        list.push({
          name: file.name || "file",
          mime: file.type || "application/octet-stream",
          size: file.size,
          preview: picture ? URL.createObjectURL(file) : null,
          data: await base64(file),
        });
      } catch (e) {
        problem(`Could not read ${original.name}: ${e}`);
      }
      loading--;
      draw();
    }
  }

  /** A picture on the clipboard that the paste event did not carry. */
  async function fromClipboard() {
    try {
      const bytes = await invoke<ArrayBuffer>("chat_clipboard_image");
      await add([new File([bytes], "pasted.png", { type: "image/png" })]);
    } catch {
      // Nothing to paste.
    }
  }

  window.addEventListener("paste", (event) => {
    if (!event.isTrusted || !event.clipboardData) return;
    const files = [...event.clipboardData.files];
    if (files.length) {
      event.preventDefault();
      const stamp = new Date().toLocaleTimeString([], { hour12: false }).replace(/\D/g, "");
      // Screenshots all arrive as "image.png"; tell them apart.
      void add(files.map((f) => (f.name === "image.png" ? new File([f], `pasted-${stamp}.png`, { type: f.type }) : f)));
    } else if (!event.clipboardData.getData("text/plain")) {
      event.preventDefault();
      void fromClipboard();
    }
  });

  let inside = 0;
  const carrying = (event: DragEvent) => event.dataTransfer?.types.includes("Files") ?? false;
  const dragging = (on: boolean) => document.body.classList.toggle("dropping", on);
  window.addEventListener("dragenter", (event) => {
    if (!carrying(event)) return;
    event.preventDefault();
    inside++;
    dragging(true);
  });
  window.addEventListener("dragover", (event) => {
    if (carrying(event)) event.preventDefault();
  });
  window.addEventListener("dragleave", (event) => {
    if (carrying(event) && --inside <= 0) dragging(false);
  });
  window.addEventListener("drop", (event) => {
    event.preventDefault();
    inside = 0;
    dragging(false);
    if (event.isTrusted && event.dataTransfer?.files.length) void add([...event.dataTransfer.files]);
  });

  return {
    add,
    get ready() {
      return loading === 0;
    },
    get count() {
      return list.length;
    },
    /** Hand over what is attached; `put` gives it back if sending failed. */
    take(): Attachment[] {
      const taken = list;
      list = [];
      draw();
      return taken;
    },
    put(items: Attachment[]) {
      list = [...items, ...list];
      draw();
    },
  };
}
