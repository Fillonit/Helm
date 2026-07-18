import { useEffect, useRef } from "react";

export interface Hotkey {
  /** Lowercased `KeyboardEvent.key`, e.g. "n", "enter", "escape", "c". */
  key: string;
  /** Requires ⌘ (macOS) or Ctrl to be held. */
  mod?: boolean;
  /** Requires Shift to be held. */
  shift?: boolean;
  handler: (e: KeyboardEvent) => void;
  /** When false the binding is skipped this render. Defaults to true. */
  enabled?: boolean;
}

/**
 * Register global keyboard shortcuts through a single window `keydown` listener.
 * Bindings are read from a ref refreshed every render, so the listener attaches
 * once and never re-subscribes as handlers or their dependencies change (no
 * churn, no stale closures). The first matching, enabled binding wins.
 */
export function useHotkeys(hotkeys: Hotkey[]): void {
  const ref = useRef(hotkeys);
  ref.current = hotkeys;

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      const key = e.key.toLowerCase();
      for (const hk of ref.current) {
        if (hk.enabled === false) continue;
        if (Boolean(hk.mod) !== (e.metaKey || e.ctrlKey)) continue;
        if (Boolean(hk.shift) !== e.shiftKey) continue;
        if (key !== hk.key) continue;
        hk.handler(e);
        return;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
