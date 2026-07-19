import { useLayoutEffect, useRef, useState } from "react";
import { ArrowUp } from "lucide-react";
import type { SessionState } from "../lib/protocol";
import { overlayOpen } from "../lib/overlay";
import { useHotkeys } from "../lib/useHotkeys";

const MAX_HEIGHT_PX = 148; // ~6 lines of prose plus padding

const ENDED: SessionState[] = ["done", "errored", "interrupted"];

/**
 * Bottom-pinned message composer. ⌘Enter sends (plain Enter inserts a newline —
 * this is a desktop tool); the textarea auto-grows up to six lines. The input
 * is disabled while the agent is busy (Escape then fires the interrupt,
 * deferring to any open overlay), when the session has ended, or when the
 * daemon is offline — each with an explanatory hint. A failed send restores the
 * typed text and shows an inline error. Sends raw text (no trailing newline).
 */
export function Composer({
  agent,
  state,
  daemonDown = false,
  onSend,
  onInterrupt,
}: {
  agent: string;
  state: SessionState;
  daemonDown?: boolean;
  onSend: (text: string) => Promise<void>;
  onInterrupt: () => void;
}): JSX.Element {
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const running = state === "running";
  const busy = running || state === "starting";
  const ended = ENDED.includes(state);
  const blocked = daemonDown || ended || busy;
  const canSend = !blocked && text.trim().length > 0;

  useLayoutEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT_PX)}px`;
  }, [text]);

  // The textarea is disabled while running, so it can't capture Escape itself;
  // listen at the window level. Defer to any open overlay (dialog or menu) so a
  // single Escape dismisses that first rather than interrupting the session.
  useHotkeys([
    {
      key: "escape",
      enabled: running,
      handler: (e) => {
        if (overlayOpen()) return;
        e.preventDefault();
        onInterrupt();
      },
    },
  ]);

  const submit = async (): Promise<void> => {
    if (!canSend) return;
    const pending = text;
    setText("");
    setError(null);
    try {
      await onSend(pending);
    } catch (err) {
      // Restore what the user typed so the message isn't lost on failure, and
      // surface the daemon's actual reason (not a misleading connection guess).
      setText(pending);
      const reason = typeof err === "string" ? err : (err as Error)?.message;
      setError(reason ? `Couldn't send: ${reason}` : "Couldn't send.");
    }
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>): void => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      void submit();
    }
  };

  const hint = daemonDown
    ? "Daemon offline — reconnecting…"
    : ended
      ? "Session ended — start a new tab"
      : running
        ? "agent is working — ⎋ to interrupt"
        : "⌘⏎ to send · ⏎ for newline";

  return (
    <div className="shrink-0 px-4 pb-3 pt-1">
      <div className="mx-auto max-w-[700px]">
        <div className="flex items-end gap-2 rounded-[var(--r-lg)] border border-line bg-card px-3 py-2 shadow-[var(--shadow-card),inset_0_1px_0_var(--hl)] transition-colors focus-within:border-[color-mix(in_srgb,var(--accent)_45%,transparent)] focus-within:shadow-[var(--shadow-card),0_0_0_3px_color-mix(in_srgb,var(--accent)_11%,transparent)]">
          <textarea
            ref={textareaRef}
            rows={1}
            value={text}
            disabled={blocked}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={onKeyDown}
            placeholder={blocked ? "" : `Message ${agent}…`}
            className="flex-1 resize-none select-text self-center bg-transparent font-ui text-[13px] leading-relaxed text-ink outline-none placeholder:text-ink-3 disabled:opacity-60"
            style={{ maxHeight: MAX_HEIGHT_PX }}
          />
          <button
            type="button"
            aria-label="Send message"
            disabled={!canSend}
            onClick={() => void submit()}
            className="flex size-8 shrink-0 items-center justify-center rounded-[var(--r)] bg-accent text-accent-contrast shadow-[0_2px_10px_color-mix(in_srgb,var(--accent)_35%,transparent),inset_0_1px_0_color-mix(in_srgb,white_18%,transparent)] transition-all hover:bg-accent-hover active:bg-accent-active disabled:opacity-30 disabled:shadow-none"
          >
            <ArrowUp size={16} strokeWidth={2.5} aria-hidden />
          </button>
        </div>
        {error ? (
          <p
            role="alert"
            className="mt-1.5 px-1 text-[11px] text-[var(--status-error)]"
          >
            {error}
          </p>
        ) : hint ? (
          <p className="mt-1.5 px-1 text-[11px] text-ink-3">{hint}</p>
        ) : null}
      </div>
    </div>
  );
}
