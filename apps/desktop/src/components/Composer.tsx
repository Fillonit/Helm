import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowUp } from "lucide-react";
import type { SessionState } from "../lib/protocol";

const MAX_HEIGHT_PX = 148; // ~6 lines of prose plus padding

/**
 * Bottom-pinned message composer. ⌘Enter sends (plain Enter inserts a newline —
 * this is a desktop tool); the textarea auto-grows up to six lines. While the
 * agent is running the input is disabled with an interrupt hint and Escape
 * fires the interrupt. Sends raw text (no trailing newline).
 */
export function Composer({
  agent,
  state,
  onSend,
  onInterrupt,
}: {
  agent: string;
  state: SessionState;
  onSend: (text: string) => void;
  onInterrupt: () => void;
}): JSX.Element {
  const [text, setText] = useState("");
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const running = state === "running";
  const busy = running || state === "starting";
  const canSend = !busy && text.trim().length > 0;

  useLayoutEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT_PX)}px`;
  }, [text]);

  // The textarea is disabled while running, so it can't capture Escape itself;
  // listen at the window level to keep the interrupt shortcut working.
  useEffect(() => {
    if (!running) return;
    const onKey = (e: KeyboardEvent): void => {
      if (e.key !== "Escape") return;
      // Let an open dialog consume Escape (to dismiss itself) before the
      // running session treats it as an interrupt.
      if (document.querySelector('[role="dialog"]')) return;
      e.preventDefault();
      onInterrupt();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [running, onInterrupt]);

  const submit = (): void => {
    if (!canSend) return;
    onSend(text);
    setText("");
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>): void => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      submit();
    }
  };

  return (
    <div className="shrink-0 px-4 pb-2">
      <div className="mx-auto max-w-[760px]">
        <div className="flex items-end gap-2 rounded-xl border border-line bg-raised px-3 py-2">
          <textarea
            ref={textareaRef}
            rows={1}
            value={text}
            disabled={busy}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={onKeyDown}
            placeholder={busy ? "" : `Message ${agent}…`}
            className="flex-1 resize-none select-text self-center bg-transparent font-ui text-[13px] leading-relaxed text-ink outline-none placeholder:text-ink-3 disabled:opacity-60"
            style={{ maxHeight: MAX_HEIGHT_PX }}
          />
          <button
            type="button"
            aria-label="Send message"
            disabled={!canSend}
            onClick={submit}
            className="flex size-7 shrink-0 items-center justify-center rounded-full bg-accent text-accent-contrast transition-colors hover:bg-accent-hover active:bg-accent-active disabled:opacity-30"
          >
            <ArrowUp size={16} strokeWidth={2.5} aria-hidden />
          </button>
        </div>
        {running ? (
          <p className="mt-1.5 px-1 text-[11px] text-ink-3">
            agent is working — ⎋ to interrupt
          </p>
        ) : null}
      </div>
    </div>
  );
}
