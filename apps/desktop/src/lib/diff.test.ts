import { describe, expect, it } from "vitest";
import { parseUnifiedDiff, toSplitRows, wordDiff } from "./diff";

const SAMPLE = `diff --git a/f.ts b/f.ts
index 111..222 100644
--- a/f.ts
+++ b/f.ts
@@ -1,4 +1,4 @@
 const x = 1;
-const y = oldValue;
+const y = newValue;
 const z = 3;
\\ No newline at end of file`;

describe("parseUnifiedDiff", () => {
  it("assigns kinds and old/new line numbers, stripping markers and meta", () => {
    const hunks = parseUnifiedDiff(SAMPLE);
    expect(hunks).toHaveLength(1);
    const rows = hunks[0].rows;
    expect(rows.map((r) => [r.kind, r.oldNo, r.newNo, r.text])).toEqual([
      ["context", 1, 1, "const x = 1;"],
      ["del", 2, null, "const y = oldValue;"],
      ["add", null, 2, "const y = newValue;"],
      ["context", 3, 3, "const z = 3;"],
    ]);
  });

  it("annotates word-level spans for a paired del/add line", () => {
    const hunks = parseUnifiedDiff(SAMPLE);
    const del = hunks[0].rows.find((r) => r.kind === "del")!;
    const add = hunks[0].rows.find((r) => r.kind === "add")!;
    // Only the changed word is spanned, not the whole line.
    expect(del.text.slice(del.intra[0].start, del.intra[0].end)).toBe(
      "oldValue",
    );
    expect(add.text.slice(add.intra[0].start, add.intra[0].end)).toBe(
      "newValue",
    );
  });

  it("skips the diff preamble before the first hunk", () => {
    const rows = parseUnifiedDiff(SAMPLE)[0].rows;
    expect(rows.some((r) => r.text.startsWith("diff --git"))).toBe(false);
    expect(rows.some((r) => r.text.startsWith("index "))).toBe(false);
  });
});

describe("wordDiff", () => {
  it("marks only the differing word", () => {
    const [del, add] = wordDiff("const y = oldValue;", "const y = newValue;");
    expect(del).toHaveLength(1);
    expect(add).toHaveLength(1);
  });

  it("returns no spans for identical lines", () => {
    const [del, add] = wordDiff("same line", "same line");
    expect(del).toEqual([]);
    expect(add).toEqual([]);
  });

  it("spans a pure insertion on the new side only", () => {
    const [del, add] = wordDiff("a c", "a b c");
    expect(del).toEqual([]);
    expect(add.length).toBeGreaterThan(0);
  });
});

describe("toSplitRows", () => {
  it("puts context on both sides and pairs a del with its add", () => {
    const hunk = parseUnifiedDiff(SAMPLE)[0];
    const split = toSplitRows(hunk);
    expect(
      split.map((r) => [r.left?.kind ?? null, r.right?.kind ?? null]),
    ).toEqual([
      ["context", "context"],
      ["del", "add"],
      ["context", "context"],
    ]);
  });

  it("pairs surplus additions with a blank left cell", () => {
    const diff = `@@ -1,1 +1,3 @@
 keep
+added one
+added two`;
    const split = toSplitRows(parseUnifiedDiff(diff)[0]);
    expect(
      split.map((r) => [r.left?.kind ?? null, r.right?.kind ?? null]),
    ).toEqual([
      ["context", "context"],
      [null, "add"],
      [null, "add"],
    ]);
  });
});
