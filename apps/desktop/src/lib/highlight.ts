// Syntax highlighting for the diff viewer, built on Prism. Produces flat
// segments that carry both a syntax token type (for foreground colour) and a
// `changed` flag (for the word-level diff tint), so the two can be rendered in
// one pass without the token systems fighting each other.

import Prism from "prismjs";
// Component grammars, imported in dependency order (each registers on Prism).
import "prismjs/components/prism-markup";
import "prismjs/components/prism-clike";
import "prismjs/components/prism-javascript";
import "prismjs/components/prism-css";
import "prismjs/components/prism-jsx";
import "prismjs/components/prism-typescript";
import "prismjs/components/prism-tsx";
import "prismjs/components/prism-json";
import "prismjs/components/prism-rust";
import "prismjs/components/prism-python";
import "prismjs/components/prism-go";
import "prismjs/components/prism-bash";
import "prismjs/components/prism-yaml";
import "prismjs/components/prism-toml";
import "prismjs/components/prism-markdown";
import "prismjs/components/prism-sql";
import "prismjs/components/prism-c";
import "prismjs/components/prism-cpp";
import "prismjs/components/prism-java";
import type { Span } from "./diff";

/** A run of text sharing a syntax type and diff state. */
export interface Segment {
  text: string;
  /** Prism token type (e.g. "keyword", "string") or null for plain text. */
  type: string | null;
  /** Inside a word-level change span. */
  changed: boolean;
}

const EXT_TO_LANG: Record<string, string> = {
  ts: "typescript",
  mts: "typescript",
  cts: "typescript",
  tsx: "tsx",
  js: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  jsx: "jsx",
  json: "json",
  rs: "rust",
  py: "python",
  go: "go",
  sh: "bash",
  bash: "bash",
  zsh: "bash",
  yml: "yaml",
  yaml: "yaml",
  toml: "toml",
  md: "markdown",
  markdown: "markdown",
  sql: "sql",
  css: "css",
  html: "markup",
  htm: "markup",
  xml: "markup",
  svg: "markup",
  c: "c",
  h: "c",
  cpp: "cpp",
  cc: "cpp",
  cxx: "cpp",
  hpp: "cpp",
  java: "java",
};

/** Map a file path to a Prism language id, or null when unknown. */
export function languageFromPath(path: string): string | null {
  const base = path.split("/").pop() ?? path;
  const dot = base.lastIndexOf(".");
  if (dot < 0) return null;
  const ext = base.slice(dot + 1).toLowerCase();
  return EXT_TO_LANG[ext] ?? null;
}

interface FlatToken {
  text: string;
  type: string | null;
}

/** Recursively flatten Prism's token tree to leaf runs, keeping each run's type. */
function flatten(
  token: string | Prism.Token,
  inherited: string | null,
  out: FlatToken[],
): void {
  if (typeof token === "string") {
    out.push({ text: token, type: inherited });
    return;
  }
  const type = token.type ?? inherited;
  const content = token.content;
  if (typeof content === "string") {
    out.push({ text: content, type });
  } else if (Array.isArray(content)) {
    for (const child of content) flatten(child, type, out);
  } else {
    flatten(content, type, out);
  }
}

function tokenize(text: string, lang: string | null): FlatToken[] {
  const grammar = lang ? Prism.languages[lang] : undefined;
  if (!grammar) return [{ text, type: null }];
  const out: FlatToken[] = [];
  for (const t of Prism.tokenize(text, grammar)) flatten(t, null, out);
  return out;
}

/**
 * Highlight one line and split it at word-diff span boundaries, yielding
 * segments that each carry a syntax type and a `changed` flag. `spans` are
 * merged, non-overlapping character ranges (as produced by `wordDiff`).
 */
export function toSegments(
  text: string,
  lang: string | null,
  spans: Span[],
): Segment[] {
  const tokens = tokenize(text, lang);
  if (spans.length === 0) {
    return tokens.map((t) => ({ text: t.text, type: t.type, changed: false }));
  }
  const segments: Segment[] = [];
  let offset = 0;
  for (const tok of tokens) {
    const start = offset;
    const end = offset + tok.text.length;
    offset = end;
    // Cut points: token edges plus any span edge falling inside the token.
    const cuts = new Set<number>([start, end]);
    for (const s of spans) {
      if (s.start > start && s.start < end) cuts.add(s.start);
      if (s.end > start && s.end < end) cuts.add(s.end);
    }
    const sorted = [...cuts].sort((a, b) => a - b);
    for (let k = 0; k < sorted.length - 1; k++) {
      const a = sorted[k];
      const b = sorted[k + 1];
      const changed = spans.some((s) => s.start <= a && b <= s.end);
      segments.push({
        text: tok.text.slice(a - start, b - start),
        type: tok.type,
        changed,
      });
    }
  }
  return segments;
}
