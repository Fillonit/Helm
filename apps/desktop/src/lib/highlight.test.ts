import { describe, expect, it } from "vitest";
import { languageFromPath, toSegments } from "./highlight";

describe("languageFromPath", () => {
  it("maps common extensions and returns null for unknown", () => {
    expect(languageFromPath("src/foo.tsx")).toBe("tsx");
    expect(languageFromPath("main.rs")).toBe("rust");
    expect(languageFromPath("README")).toBeNull();
  });
});

describe("toSegments", () => {
  it("produces syntax types for known languages", () => {
    const segs = toSegments("const x = 1;", "typescript", []);
    expect(segs.map((s) => s.text).join("")).toBe("const x = 1;");
    expect(segs.some((s) => s.type === "keyword")).toBe(true);
  });

  it("marks changed spans while preserving text and syntax", () => {
    const text = "const y = newValue;";
    const spans = [{ start: 10, end: 18 }]; // "newValue"
    const segs = toSegments(text, "typescript", spans);
    expect(segs.map((s) => s.text).join("")).toBe(text);
    const changed = segs.filter((s) => s.changed).map((s) => s.text).join("");
    expect(changed).toBe("newValue");
  });

  it("falls back to a single plain segment for unknown languages", () => {
    const segs = toSegments("whatever", null, []);
    expect(segs).toEqual([{ text: "whatever", type: null, changed: false }]);
  });
});
