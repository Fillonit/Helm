import { useEffect, useState } from "react";
import { X } from "lucide-react";
import { fileDiff } from "../lib/client";

type LineKind = "add" | "del" | "hunk" | "meta" | "context";

function classify(line: string): LineKind {
  if (line.startsWith("@@")) return "hunk";
  if (
    line.startsWith("+++") ||
    line.startsWith("---") ||
    line.startsWith("diff ") ||
    line.startsWith("index ") ||
    line.startsWith("new file") ||
    line.startsWith("deleted file") ||
    line.startsWith("rename ") ||
    line.startsWith("similarity ") ||
    line.startsWith("Binary ")
  ) {
    return "meta";
  }
  if (line.startsWith("+")) return "add";
  if (line.startsWith("-")) return "del";
  return "context";
}

const ROW_BG: Record<LineKind, string | undefined> = {
  add: "color-mix(in srgb, var(--status-done) 11%, transparent)",
  del: "color-mix(in srgb, var(--status-error) 11%, transparent)",
  hunk: "color-mix(in srgb, var(--accent) 8%, transparent)",
  meta: undefined,
  context: undefined,
};
const ROW_FG: Record<LineKind, string> = {
  add: "color-mix(in srgb, var(--status-done) 72%, var(--text))",
  del: "color-mix(in srgb, var(--status-error) 74%, var(--text))",
  hunk: "var(--accent-hover)",
  meta: "var(--text-fainter)",
  context: "var(--text-secondary)",
};

/**
 * Full-screen overlay showing one file's unified diff. Fetches the diff once on
 * open, colours add/del/hunk lines, and closes on Escape, backdrop click, or the
 * close button.
 */
export function DiffViewer({
  workspaceId,
  path,
  onClose,
}: {
  workspaceId: number;
  path: string;
  onClose: () => void;
}): JSX.Element {
  const [diff, setDiff] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setDiff(null);
    setFailed(false);
    fileDiff(workspaceId, path)
      .then((d) => {
        if (!cancelled) setDiff(d);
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

  const lines = diff ? diff.split("\n") : [];
  const empty = diff !== null && diff.trim() === "";

  return (
    <div
      className="scrim-in fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-8 backdrop-blur-[2px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={`Diff for ${path}`}
        onMouseDown={(e) => e.stopPropagation()}
        className="dialog-in flex h-full w-full max-w-[1040px] flex-col overflow-hidden rounded-[var(--r-lg)] border border-line bg-card shadow-[var(--shadow-pop),inset_0_1px_0_var(--hl)]"
      >
        <header className="flex h-12 shrink-0 items-center gap-2 border-b border-line-subtle px-4">
          <span className="min-w-0 flex-1 truncate font-mono text-[12.5px] text-ink">
            {path}
          </span>
          <button
            type="button"
            aria-label="Close diff"
            onClick={onClose}
            className="grid size-7 shrink-0 place-items-center rounded-[var(--r-sm)] text-ink-3 transition-colors hover:bg-card-2 hover:text-ink"
          >
            <X size={15} strokeWidth={2} aria-hidden />
          </button>
        </header>

        <div className="min-h-0 flex-1 overflow-auto bg-canvas">
          {diff === null && !failed ? (
            <p className="p-6 text-[13px] text-ink-3">Loading diff…</p>
          ) : failed ? (
            <p className="p-6 text-[13px] text-[var(--status-error)]">
              Couldn't load the diff for this file.
            </p>
          ) : empty ? (
            <p className="p-6 text-[13px] text-ink-3">
              No textual diff (the file may be binary or unchanged vs the base
              branch).
            </p>
          ) : (
            <div className="min-w-full py-1.5 font-mono text-[12px] leading-[1.6]">
              {lines.map((line, i) => {
                const kind = classify(line);
                return (
                  <div
                    key={i}
                    className="whitespace-pre px-4"
                    style={{ background: ROW_BG[kind], color: ROW_FG[kind] }}
                  >
                    {line === "" ? " " : line}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
