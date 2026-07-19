import { useEffect, useRef } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import type { EventEnvelope } from "../lib/protocol";
import { resizeSession, sendRawToSession } from "../lib/client";

/** Resolve a design token to its computed value (xterm renders to canvas and
 * cannot read CSS variables, so the theme is materialised from the tokens). */
function token(name: string): string {
  return getComputedStyle(document.documentElement)
    .getPropertyValue(name)
    .trim();
}

/** Decode a base64 PTY chunk into raw bytes so xterm receives the exact stream
 * (UTF-8 and control codes intact) rather than a lossy string round-trip. */
function base64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

/**
 * Embedded terminal for a PTY-adapter session. Mounts an @xterm/xterm instance
 * themed from the design tokens, keeps it sized to its container via a FitAddon
 * driven by a ResizeObserver, replays the session's buffered `pty_output` events
 * in seq order (tracking the last written seq in a ref so re-renders only append
 * new output), and forwards every keystroke to the daemon as raw bytes.
 *
 * The owning `WorkspaceView` keys this component by session id, so each session
 * gets a fresh terminal with its own scrollback and replay cursor.
 */
export function TerminalPane({
  sessionId,
  events,
}: {
  sessionId: number;
  events: EventEnvelope[];
}): JSX.Element {
  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const lastWrittenSeqRef = useRef(0);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;

    // A fresh terminal has an empty buffer, so replay from scratch. Resetting
    // here (not just on init) covers a StrictMode remount, where the refs
    // survive but the xterm instance is recreated.
    lastWrittenSeqRef.current = 0;

    const term = new Terminal({
      fontFamily: token("--font-mono"),
      fontSize: 12.5,
      cursorBlink: true,
      allowProposedApi: true,
      theme: {
        background: token("--bg"),
        foreground: token("--text"),
        cursor: token("--accent"),
        cursorAccent: token("--bg"),
        selectionBackground: token("--accent-dim"),
      },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host);

    // Fit xterm to the container AND tell the daemon PTY the new size, so the
    // child (e.g. a full-screen TUI) draws at exactly the width xterm renders.
    // Without this the PTY keeps its spawn-time size and TUIs wrap into noise.
    let lastCols = 0;
    let lastRows = 0;
    const syncSize = (): void => {
      if (host.clientWidth <= 0 || host.clientHeight <= 0) return;
      fit.fit(); // throws on a 0-dimension — guarded above
      if (term.cols === lastCols && term.rows === lastRows) return;
      lastCols = term.cols;
      lastRows = term.rows;
      void resizeSession(sessionId, term.cols, term.rows);
    };
    syncSize();
    term.focus();
    termRef.current = term;

    const dispose = term.onData(
      (data) => void sendRawToSession(sessionId, data),
    );

    // Debounce resize storms (drag-resize) into a single trailing sync.
    let resizeTimer: ReturnType<typeof setTimeout> | undefined;
    const observer = new ResizeObserver(() => {
      if (resizeTimer) clearTimeout(resizeTimer);
      resizeTimer = setTimeout(syncSize, 80);
    });
    observer.observe(host);

    return () => {
      if (resizeTimer) clearTimeout(resizeTimer);
      observer.disconnect();
      dispose.dispose();
      term.dispose();
      termRef.current = null;
    };
  }, [sessionId]);

  // Append any pty_output not yet written. Events arrive pre-sorted by seq from
  // the store, so a single monotonic cursor is enough to avoid duplicates.
  useEffect(() => {
    const term = termRef.current;
    if (!term || events.length === 0) return;
    for (const env of events) {
      if (env.seq <= lastWrittenSeqRef.current) continue;
      if (env.event.type === "pty_output") {
        term.write(base64ToBytes(env.event.data_base64));
      }
    }
    lastWrittenSeqRef.current = events[events.length - 1].seq;
  }, [events]);

  return (
    <div
      ref={hostRef}
      className="min-h-0 flex-1 overflow-hidden bg-bg px-3 py-2"
    />
  );
}
