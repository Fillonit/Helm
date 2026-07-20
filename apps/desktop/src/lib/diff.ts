// Pure parsing for the diff viewer: turn a unified `git diff` into structured
// hunks with per-row old/new line numbers, and compute word-level intra-line
// changes for paired removed/added lines. No React, no I/O — unit-tested.

export type RowKind = "context" | "add" | "del";

/** A changed character range within a row's text (half-open [start, end)). */
export interface Span {
  start: number;
  end: number;
}

export interface DiffRow {
  kind: RowKind;
  /** 1-based line number on the old side, or null for additions. */
  oldNo: number | null;
  /** 1-based line number on the new side, or null for deletions. */
  newNo: number | null;
  /** Line content with the leading +/-/space marker stripped. */
  text: string;
  /** Word-level changed ranges within `text` (empty when not applicable). */
  intra: Span[];
}

export interface DiffHunk {
  /** The raw `@@ -a,b +c,d @@` header (with any trailing section context). */
  header: string;
  rows: DiffRow[];
}

/** Lines that introduce file-level metadata rather than hunk content. */
function isFileMeta(line: string): boolean {
  return (
    line.startsWith("diff ") ||
    line.startsWith("index ") ||
    line.startsWith("--- ") ||
    line.startsWith("+++ ") ||
    line.startsWith("new file") ||
    line.startsWith("deleted file") ||
    line.startsWith("old mode") ||
    line.startsWith("new mode") ||
    line.startsWith("rename ") ||
    line.startsWith("copy ") ||
    line.startsWith("similarity ") ||
    line.startsWith("dissimilarity ") ||
    line.startsWith("Binary ")
  );
}

const HUNK_RE = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/;

/**
 * Parse a unified diff body into hunks. Unrecognised preamble (the `diff --git`
 * header block) is skipped; parsing is driven by `@@` hunk headers. Line numbers
 * are assigned as the hunk is walked.
 */
export function parseUnifiedDiff(diff: string): DiffHunk[] {
  const hunks: DiffHunk[] = [];
  let current: DiffHunk | null = null;
  let oldNo = 0;
  let newNo = 0;

  for (const line of diff.split("\n")) {
    const m = HUNK_RE.exec(line);
    if (m) {
      current = { header: line, rows: [] };
      hunks.push(current);
      oldNo = Number(m[1]);
      newNo = Number(m[2]);
      continue;
    }
    if (!current) continue; // preamble before the first hunk
    if (line.startsWith("\\")) continue; // "\ No newline at end of file"
    if (isFileMeta(line)) continue;

    const marker = line[0] ?? " ";
    const text = line.slice(1);
    if (marker === "+") {
      current.rows.push({ kind: "add", oldNo: null, newNo, text, intra: [] });
      newNo += 1;
    } else if (marker === "-") {
      current.rows.push({ kind: "del", oldNo, newNo: null, text, intra: [] });
      oldNo += 1;
    } else {
      current.rows.push({ kind: "context", oldNo, newNo, text, intra: [] });
      oldNo += 1;
      newNo += 1;
    }
  }

  for (const hunk of hunks) annotateWordDiff(hunk);
  return hunks;
}

/**
 * Fill each row's `intra` spans by pairing equal-length runs of removed lines
 * immediately followed by added lines within a hunk. Equal-length blocks pair
 * line-for-line (the overwhelmingly common edit shape); unequal blocks are left
 * as plain line-level changes rather than guessing a noisy alignment.
 */
function annotateWordDiff(hunk: DiffHunk): void {
  const rows = hunk.rows;
  let i = 0;
  while (i < rows.length) {
    if (rows[i].kind !== "del") {
      i += 1;
      continue;
    }
    let d = i;
    while (d < rows.length && rows[d].kind === "del") d += 1;
    let a = d;
    while (a < rows.length && rows[a].kind === "add") a += 1;
    const dels = d - i;
    const adds = a - d;
    if (dels > 0 && dels === adds) {
      for (let k = 0; k < dels; k++) {
        const del = rows[i + k];
        const add = rows[d + k];
        const [delSpans, addSpans] = wordDiff(del.text, add.text);
        del.intra = delSpans;
        add.intra = addSpans;
      }
    }
    i = a > i ? a : i + 1;
  }
}

/** One aligned row of the side-by-side view: old on the left, new on the right. */
export interface SplitRow {
  left: DiffRow | null;
  right: DiffRow | null;
}

/**
 * Reshape a hunk into aligned side-by-side rows. Context lines occupy both
 * sides; a run of removals is zipped with the following run of additions
 * (index-for-index), and any surplus on either side pairs with a blank cell.
 */
export function toSplitRows(hunk: DiffHunk): SplitRow[] {
  const rows = hunk.rows;
  const out: SplitRow[] = [];
  let i = 0;
  while (i < rows.length) {
    if (rows[i].kind === "context") {
      out.push({ left: rows[i], right: rows[i] });
      i += 1;
      continue;
    }
    let d = i;
    while (d < rows.length && rows[d].kind === "del") d += 1;
    let a = d;
    while (a < rows.length && rows[a].kind === "add") a += 1;
    const dels = rows.slice(i, d);
    const adds = rows.slice(d, a);
    const n = Math.max(dels.length, adds.length);
    for (let k = 0; k < n; k++) {
      out.push({ left: dels[k] ?? null, right: adds[k] ?? null });
    }
    i = a > i ? a : i + 1;
  }
  return out;
}

/** Split a line into alternating word / non-word tokens. */
function tokenize(line: string): string[] {
  return line.match(/(\w+|\s+|[^\w\s]+)/g) ?? [];
}

/**
 * Word-level diff between two lines. Returns `[removedSpans, addedSpans]` —
 * character ranges that differ, computed via a longest-common-subsequence over
 * word tokens (so a one-word edit highlights just that word, not the whole
 * line). Adjacent changed tokens are merged into single spans.
 */
export function wordDiff(oldLine: string, newLine: string): [Span[], Span[]] {
  const a = tokenize(oldLine);
  const b = tokenize(newLine);
  const n = a.length;
  const m = b.length;

  // LCS length table.
  const lcs: number[][] = Array.from({ length: n + 1 }, () =>
    new Array<number>(m + 1).fill(0),
  );
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      lcs[i][j] =
        a[i] === b[j]
          ? lcs[i + 1][j + 1] + 1
          : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
    }
  }

  const oldChanged = new Array<boolean>(n).fill(false);
  const newChanged = new Array<boolean>(m).fill(false);
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      i += 1;
      j += 1;
    } else if (lcs[i + 1][j] >= lcs[i][j + 1]) {
      oldChanged[i] = true;
      i += 1;
    } else {
      newChanged[j] = true;
      j += 1;
    }
  }
  while (i < n) oldChanged[i++] = true;
  while (j < m) newChanged[j++] = true;

  return [spansFrom(a, oldChanged), spansFrom(b, newChanged)];
}

/** Convert a per-token changed flag into merged character spans. */
function spansFrom(tokens: string[], changed: boolean[]): Span[] {
  const spans: Span[] = [];
  let offset = 0;
  for (let t = 0; t < tokens.length; t++) {
    const len = tokens[t].length;
    if (changed[t]) {
      const last = spans[spans.length - 1];
      if (last && last.end === offset) last.end = offset + len;
      else spans.push({ start: offset, end: offset + len });
    }
    offset += len;
  }
  return spans;
}
