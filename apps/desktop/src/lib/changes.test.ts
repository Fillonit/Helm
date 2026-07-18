import { describe, expect, it } from "vitest";
import {
  diffTotals,
  fileName,
  groupByDirectory,
  middleEllipsis,
} from "./changes";
import type { FileChange } from "./protocol";

const fc = (path: string, additions = 0, deletions = 0): FileChange => ({
  path,
  additions,
  deletions,
  kind: "modified",
});

describe("groupByDirectory", () => {
  it("groups files by parent directory in path order", () => {
    const groups = groupByDirectory([
      fc("src/a.ts"),
      fc("src/b.ts"),
      fc("src/lib/c.ts"),
    ]);
    expect(groups.map((g) => g.dir)).toEqual(["src", "src/lib"]);
    expect(groups[0].files.map((f) => f.path)).toEqual([
      "src/a.ts",
      "src/b.ts",
    ]);
    expect(groups[1].files.map((f) => f.path)).toEqual(["src/lib/c.ts"]);
  });

  it("places root-level files in the empty-dir group", () => {
    const groups = groupByDirectory([fc("README.md"), fc("src/a.ts")]);
    expect(groups[0].dir).toBe("");
    expect(groups[0].files.map((f) => f.path)).toEqual(["README.md"]);
  });

  it("returns no groups for an empty list", () => {
    expect(groupByDirectory([])).toEqual([]);
  });
});

describe("fileName", () => {
  it("returns the last segment", () => {
    expect(fileName("src/lib/client.ts")).toBe("client.ts");
    expect(fileName("README.md")).toBe("README.md");
  });
});

describe("diffTotals", () => {
  it("sums additions and deletions", () => {
    const totals = diffTotals([fc("a", 3, 1), fc("b", 2, 4)]);
    expect(totals).toEqual({ additions: 5, deletions: 5 });
  });

  it("is zero for no files", () => {
    expect(diffTotals([])).toEqual({ additions: 0, deletions: 0 });
  });
});

describe("middleEllipsis", () => {
  it("leaves short strings untouched", () => {
    expect(middleEllipsis("src/lib", 36)).toBe("src/lib");
  });

  it("elides the middle of long strings and keeps both ends", () => {
    const out = middleEllipsis("a/very/deeply/nested/directory/path", 20);
    expect(out).toHaveLength(20);
    expect(out).toContain("…");
    expect(out.startsWith("a/very")).toBe(true);
    expect(out.endsWith("path")).toBe(true);
  });
});
