import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";

/** Listen to a Tauri event for the component's lifetime. */
export function useTauriEvent<T>(name: string, handler: (payload: T) => void) {
  const latest = useRef(handler);
  latest.current = handler;
  useEffect(() => {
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
  useTauriEvent(event ?? "app://never", () => void refresh());
  return [data, refresh] as const;
}
