import { describe, expect, it } from "vitest";
import { ingestEnvelope, type SessionBuffer } from "./sessions";
import type { EventEnvelope } from "../lib/protocol";

const env = (seq: number, text = `m${seq}`): EventEnvelope => ({
  session_id: 1,
  seq,
  event: { type: "message", role: "assistant", text },
});

const empty = (): SessionBuffer => ({ events: [], lastSeq: 0 });

describe("ingestEnvelope", () => {
  it("appends in order and tracks lastSeq", () => {
    let buf = empty();
    buf = ingestEnvelope(buf, env(1));
    buf = ingestEnvelope(buf, env(2));
    expect(buf.events.map((e) => e.seq)).toEqual([1, 2]);
    expect(buf.lastSeq).toBe(2);
  });

  it("dedupes by seq", () => {
    let buf = empty();
    buf = ingestEnvelope(buf, env(1));
    buf = ingestEnvelope(buf, env(1, "dup"));
    expect(buf.events).toHaveLength(1);
    expect((buf.events[0].event as { text: string }).text).toBe("m1");
  });

  it("inserts out-of-order arrivals sorted", () => {
    let buf = empty();
    buf = ingestEnvelope(buf, env(2));
    buf = ingestEnvelope(buf, env(1));
    expect(buf.events.map((e) => e.seq)).toEqual([1, 2]);
    expect(buf.lastSeq).toBe(2);
  });
});
