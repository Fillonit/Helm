import { useEffect, useMemo, useState } from "react";
import { Columns2, Rows3, X } from "lucide-react";
import { fileDiff } from "../lib/client";
import {
  parseUnifiedDiff,
  toSplitRows,
  type DiffRow,
  type RowKind,
  type Span,
} from "../lib/diff";
import { languageFromPath, toSegments } from "../lib/highlight";

type Mode = "unified" | "split";

const ROW_BG: Record<RowKind, string | undefined> = {
  add: "var(--diff-add-bg)",
  del: "var(--diff-del-bg)",
  context: undefined,
};
const SIGN: Record<RowKind, string> = { add: "+", del: "−", context: " " };
const SIGN_COLOR: Record<RowKind, string> = {
  add: "var(--status-done)",
  del: "var(--status-error)",
  context: "transparent",
};

/** Highlighted code for one line, with word-level change tint composed in. */
function Code({
  text,
  lang,
  spans,
  kind,
}: {
  text: string;
  lang: string | null;
  spans: Span[];
  kind: RowKind;
}): JSX.Element {
  if (text.length === 0) return <>{"​"}</>;
  const segments = toSegments(text, lang, spans);
  const wordClass =
    kind === "add" ? "diff-word-add" : kind === "del" ? "diff-word-del" : "";
  return (
    <>
      {segments.map((s, i) => {
        const cls = [s.type ? `tok-${s.type}` : "", s.changed ? wordClass : ""]
          .filter(Boolean)
          .join(" ");
        return (
          <span key={i} className={cls || undefined}>
            {s.text}
          </span>
        );
      })}
    </>
  );
}

/** One unified row: old + new gutters, a sign column, then the code. */
function UnifiedRow({
  row,
  lang,
}: {
  row: DiffRow;
  lang: string | null;
}): JSX.Element {
  return (
    <div className="flex" style={{ background: ROW_BG[row.kind] }}>
      <span className="diff-gutter">{row.oldNo ?? ""}</span>
      <span className="diff-gutter">{row.newNo ?? ""}</span>
      <span className="diff-sign" style={{ color: SIGN_COLOR[row.kind] }}>
        {SIGN[row.kind]}
      </span>
      <code className="diff-code">
        <Code text={row.text} lang={lang} spans={row.intra} kind={row.kind} />
      </code>
    </div>
  );
}

/** One side of a split row: its own gutter + sign + code, or a blank filler. */
function SplitCell({
  row,
  lang,
}: {
  row: DiffRow | null;
  lang: string | null;
}): JSX.Element {
  if (!row)
    return <div className="diff-filler" style={{ minHeight: "1.6em" }} />;
  const no = row.kind === "del" ? row.oldNo : row.newNo;
  return (
    <div className="flex" style={{ background: ROW_BG[row.kind] }}>
      <span className="diff-gutter">{no ?? ""}</span>
      <span className="diff-sign" style={{ color: SIGN_COLOR[row.kind] }}>
        {SIGN[row.kind]}
      </span>
      <code className="diff-code">
        <Code text={row.text} lang={lang} spans={row.intra} kind={row.kind} />
      </code>
    </div>
  );
}

/**
 * Full-screen overlay showing one file's diff as a proper review surface:
 * syntax highlighting (Prism, on-brand palette), a dual old/new line-number
 * gutter, word-level intra-line change tints, and a unified ⇄ side-by-side
 * toggle. Closes on Escape, backdrop click, or the close button.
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
  const [mode, setMode] = useState<Mode>("unified");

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

  const lang = useMemo(() => languageFromPath(path), [path]);
  const hunks = useMemo(() => (diff ? parseUnifiedDiff(diff) : []), [diff]);
  const totals = useMemo(() => {
    let add = 0;
    let del = 0;
    for (const h of hunks)
      for (const r of h.rows) {
        if (r.kind === "add") add += 1;
        else if (r.kind === "del") del += 1;
      }
    return { add, del };
  }, [hunks]);

  const empty = diff !== null && hunks.length === 0;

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
        className="dialog-in flex h-full w-full max-w-[1180px] flex-col overflow-hidden rounded-[var(--r-lg)] border border-line bg-card shadow-[var(--shadow-pop),inset_0_1px_0_var(--hl)]"
      >
        <header className="flex h-12 shrink-0 items-center gap-3 border-b border-line-subtle px-4">
          <span className="min-w-0 flex-1 truncate font-mono text-[12.5px] text-ink">
            {path}
          </span>
          {lang ? (
            <span className="shrink-0 rounded-[var(--r-sm)] border border-line-subtle bg-panel px-1.5 py-0.5 font-mono text-[10px] uppercase tracking-wide text-ink-3">
              {lang}
            </span>
          ) : null}
          {diff && !empty ? (
            <span className="tnum shrink-0 font-mono text-[11px]">
              <span style={{ color: "var(--status-done)" }}>+{totals.add}</span>{" "}
              <span style={{ color: "var(--status-error)" }}>
                −{totals.del}
              </span>
            </span>
          ) : null}
          <div className="flex shrink-0 items-center gap-0.5 rounded-[var(--r-sm)] border border-line-subtle bg-panel p-0.5">
            {(["unified", "split"] as const).map((m) => {
              const active = mode === m;
              const Icon = m === "unified" ? Rows3 : Columns2;
              return (
                <button
                  key={m}
                  type="button"
                  aria-pressed={active}
                  aria-label={m === "unified" ? "Unified view" : "Split view"}
                  onClick={() => setMode(m)}
                  className={`grid size-6 place-items-center rounded-[var(--r-sm)] transition-colors ${
                    active
                      ? "bg-card-2 text-ink"
                      : "text-ink-4 hover:text-ink-2"
                  }`}
                >
                  <Icon size={13} strokeWidth={2} aria-hidden />
                </button>
              );
            })}
          </div>
          <button
            type="button"
            aria-label="Close diff"
            onClick={onClose}
            className="grid size-7 shrink-0 place-items-center rounded-[var(--r-sm)] text-ink-3 transition-colors hover:bg-card-2 hover:text-ink"
          >
            <X size={15} strokeWidth={2} aria-hidden />
          </button>
        </header>

        <div className="min-h-0 flex-1 overflow-auto bg-canvas font-mono text-[12px] leading-[1.6]">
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
          ) : mode === "unified" ? (
            hunks.map((h, hi) => (
              <div key={hi}>
                <div className="diff-hunk-header">{h.header}</div>
                <div className="w-max min-w-full">
                  {h.rows.map((r, ri) => (
                    <UnifiedRow key={ri} row={r} lang={lang} />
                  ))}
                </div>
              </div>
            ))
          ) : (
            hunks.map((h, hi) => {
              const split = toSplitRows(h);
              return (
                <div key={hi}>
                  <div className="diff-hunk-header">{h.header}</div>
                  <div className="flex">
                    <div className="min-w-0 flex-1 overflow-x-auto border-r border-line-subtle">
                      <div className="w-max min-w-full">
                        {split.map((sr, ri) => (
                          <SplitCell key={ri} row={sr.left} lang={lang} />
                        ))}
                      </div>
                    </div>
                    <div className="min-w-0 flex-1 overflow-x-auto">
                      <div className="w-max min-w-full">
                        {split.map((sr, ri) => (
                          <SplitCell key={ri} row={sr.right} lang={lang} />
                        ))}
                      </div>
                    </div>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
}
