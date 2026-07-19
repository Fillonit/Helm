import { describe, expect, it } from "vitest";
import {
  ingestEnvelope,
  latestStatusState,
  selectSession,
  sidebarState,
  unreadTabs,
  type SessionBuffer,
} from "./sessions";
import type { EventEnvelope, SessionState } from "../lib/protocol";

const env = (seq: number, text = `m${seq}`): EventEnvelope => ({
  session_id: 1,
  seq,
  event: { type: "message", role: "assistant", text },
});

const empty = (): SessionBuffer => ({ events: [], lastSeq: 0 });

const statusEnv = (seq: number, state: SessionState): EventEnvelope => ({
  session_id: 1,
  seq,
  event: { type: "status", state },
});

describe("latestStatusState", () => {
  it("returns undefined for an empty or absent buffer", () => {
    expect(latestStatusState(undefined)).toBeUndefined();
    expect(latestStatusState(empty())).toBeUndefined();
  });

  it("returns the state of the most recent status event", () => {
    const buf: SessionBuffer = {
      events: [
        statusEnv(1, "running"),
        env(2),
        statusEnv(3, "waiting_for_input"),
      ],
      lastSeq: 3,
    };
    expect(latestStatusState(buf)).toBe("waiting_for_input");
  });

  it("ignores non-status events", () => {
    const buf: SessionBuffer = { events: [env(1), env(2)], lastSeq: 2 };
    expect(latestStatusState(buf)).toBeUndefined();
  });
});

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

describe("selectSession", () => {
  it("activates the newest session on create", () => {
    const next = selectSession(
      { 1: 3 },
      { type: "activate", workspaceId: 1, sessionId: 7 },
    );
    expect(next[1]).toBe(7);
  });

  it("selects the first session on load", () => {
    const next = selectSession(
      {},
      { type: "reconcile", workspaceId: 1, sessionIds: [3, 4, 5] },
    );
    expect(next[1]).toBe(3);
  });

  it("falls back to the next remaining when the active disappears", () => {
    const next = selectSession(
      { 1: 4 },
      { type: "reconcile", workspaceId: 1, sessionIds: [3, 5] },
    );
    expect(next[1]).toBe(3);
  });
});

describe("sidebarState", () => {
  it("returns the most attention-worthy state by priority", () => {
    const states: SessionState[] = ["running", "errored", "done"];
    expect(sidebarState(states)).toBe("errored");
  });

  it("falls back to the newest session's state when none demand attention", () => {
    const states: SessionState[] = ["done", "interrupted"];
    expect(sidebarState(states)).toBe("interrupted");
  });
});

describe("unreadTabs", () => {
  it("marks an inactive tab whose buffer advanced past last-seen", () => {
    const unread = unreadTabs([1, 2, 3], 1, { 1: 9, 2: 4, 3: 0 }, { 2: 2 });
    expect(unread.has(2)).toBe(true);
  });

  it("never marks the active tab unread", () => {
    const unread = unreadTabs([1, 2], 1, { 1: 9, 2: 4 }, { 1: 3, 2: 4 });
    expect(unread.has(1)).toBe(false);
  });

  it("leaves a caught-up inactive tab clear", () => {
    const unread = unreadTabs([1, 2], 1, { 1: 9, 2: 4 }, { 2: 4 });
    expect(unread.has(2)).toBe(false);
  });
});
