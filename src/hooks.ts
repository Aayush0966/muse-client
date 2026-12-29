import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";

/** Listen to a Tauri event for the component's lifetime. Pass null to skip. */
export function useTauriEvent<T>(name: string | null, handler: (payload: T) => void) {
  const latest = useRef(handler);
  latest.current = handler;
  useEffect(() => {
    if (!name) return;
    let unlisten: (() => void) | undefined;
    let disposed = false;
    listen<T>(name, (event) => latest.current(event.payload)).then((u) => {
      if (disposed) u();
      else unlisten = u;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [name]);
}

/** A command's result, re-read when `event` fires or `args` change. */
export function useCommand<T>(command: string, args?: Record<string, unknown>, event?: string) {
  const [data, setData] = useState<T | null>(null);
  const key = JSON.stringify(args ?? {});
  const refresh = useCallback(async () => {
    try {
      setData(await invoke<T>(command, JSON.parse(key) as Record<string, unknown>));
    } catch (e) {
      console.error(`${command} failed`, e);
    }
  }, [command, key]);
  useEffect(() => void refresh(), [refresh]);
  useTauriEvent(event ?? null, () => void refresh());
  return [data, refresh] as const;
}

/** A page as it looks now, again and again, from a command that gives a PNG.
    Null: nothing to look at. */
export function useLook(command: string | null, args: Record<string, unknown>) {
  const [picture, setPicture] = useState("");
  const key = JSON.stringify(args);
  useEffect(() => {
    if (!command) return;
    let [gone, timer, held] = [false, 0, ""];
    let reading = false;
    let failures = 0;
    let unlisten: (() => void) | undefined;
    const look = async () => {
      timer = 0;
      if (document.hidden || reading) return;
      reading = true;
      try {
        const url = URL.createObjectURL(new Blob([await invoke<ArrayBuffer>(command, JSON.parse(key) as Record<string, unknown>)], { type: "image/png" }));
        if (gone) return URL.revokeObjectURL(url);
        failures = 0;
        setPicture(url);
        const old = held;
        held = url;
        if (old) window.setTimeout(() => URL.revokeObjectURL(old), 500);
      } catch {
        // Not loaded yet, sleeping, or closed: back off and stop after consecutive failures.
        failures++;
      }
      reading = false;
      if (!gone && failures < 4) {
        const delay = failures === 0 ? 1200 : Math.min(10_000, 1200 * (1 << failures));
        timer = window.setTimeout(() => void look(), delay);
      }
    };
    const resume = () => {
      if (!document.hidden && !timer && failures < 4) void look();
    };
    void listen("tabs://changed", () => {
      if (gone || document.hidden || failures === 0) return;
      failures = 0;
      window.clearTimeout(timer);
      timer = 0;
      void look();
    }).then((u) => {
      if (gone) u();
      else unlisten = u;
    });
    document.addEventListener("visibilitychange", resume);
    void look();
    return () => {
      document.removeEventListener("visibilitychange", resume);
      gone = true;
      unlisten?.();
      window.clearTimeout(timer);
      if (held) URL.revokeObjectURL(held);
      setPicture("");
    };
  }, [command, key]);
  return picture;
}
