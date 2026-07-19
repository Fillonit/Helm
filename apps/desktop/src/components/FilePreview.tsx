import { useEffect, useState } from "react";
import { X } from "lucide-react";
import { readFile } from "../lib/client";

/**
 * Full-screen overlay showing one workspace file's contents. Fetches the file
 * once on open, renders it in a scrollable mono block with a left-aligned line
 * number gutter, and closes on Escape, backdrop click, or the close button.
 */
export function FilePreview({
  workspaceId,
  path,
  onClose,
}: {
  workspaceId: number;
  path: string;
  onClose: () => void;
}): JSX.Element {
  const [content, setContent] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setContent(null);
    setFailed(false);
    readFile(workspaceId, path)
      .then((c) => {
        if (!cancelled) setContent(c);
      })
      .catch(() => {
        if (!cancelled) setFailed(true);
      });
    return () => {
      cancelled = true;
    };
  }, [workspaceId, path]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const lines = content !== null ? content.split("\n") : [];
  const empty = content !== null && content === "";

  return (
    <div
      className="scrim-in fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-8 backdrop-blur-[2px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={`Preview of ${path}`}
        onMouseDown={(e) => e.stopPropagation()}
        className="dialog-in flex h-full w-full max-w-[1040px] flex-col overflow-hidden rounded-[var(--r-lg)] border border-line bg-card shadow-[var(--shadow-pop),inset_0_1px_0_var(--hl)]"
      >
        <header className="flex h-12 shrink-0 items-center gap-2 border-b border-line-subtle px-4">
          <span className="min-w-0 flex-1 truncate font-mono text-[12.5px] text-ink">
            {path}
          </span>
          <button
            type="button"
            aria-label="Close preview"
            onClick={onClose}
            className="grid size-7 shrink-0 place-items-center rounded-[var(--r-sm)] text-ink-3 transition-colors hover:bg-card-2 hover:text-ink"
          >
            <X size={15} strokeWidth={2} aria-hidden />
          </button>
        </header>

        <div className="min-h-0 flex-1 overflow-auto bg-canvas">
          {content === null && !failed ? (
            <p className="p-6 text-[13px] text-ink-3">Loading file…</p>
          ) : failed ? (
            <p className="p-6 text-[13px] text-[var(--status-error)]">
              Couldn't load this file (it may be missing, too large, or binary).
            </p>
          ) : empty ? (
            <p className="p-6 text-[13px] text-ink-3">This file is empty.</p>
          ) : (
            <div className="min-w-full py-1.5 font-mono text-[12px] leading-[1.6]">
              {lines.map((line, i) => (
                <div key={i} className="flex whitespace-pre px-4">
                  <span
                    aria-hidden
                    className="mr-4 inline-block shrink-0 select-none text-right text-ink-4"
                    style={{ width: `${String(lines.length).length}ch` }}
                  >
                    {i + 1}
                  </span>
                  <span className="text-ink-2">{line === "" ? " " : line}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
