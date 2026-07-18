import { describe, expect, it } from "vitest";
import { pairToolEvents, type ToolItem } from "./toolPairing";
import type { EventEnvelope, SessionEvent } from "../../lib/protocol";

const env = (seq: number, event: SessionEvent): EventEnvelope => ({
  session_id: 1,
  seq,
  event,
});

describe("pairToolEvents", () => {
  it("groups a call and its result by id into one tool item", () => {
    const items = pairToolEvents([
      env(1, {
        type: "tool_call",
        id: "t1",
        name: "bash",
        input: { command: "echo hi" },
      }),
      env(2, { type: "tool_result", id: "t1", output: "hi", is_error: false }),
    ]);

    expect(items).toHaveLength(1);
    const tool = items[0] as ToolItem;
    expect(tool.kind).toBe("tool");
    expect(tool.id).toBe("t1");
    expect(tool.result).toEqual({ output: "hi", is_error: false });
  });

  it("keeps an unpaired call pending", () => {
    const items = pairToolEvents([
      env(1, { type: "tool_call", id: "t1", name: "bash", input: {} }),
    ]);

    expect(items).toHaveLength(1);
    expect((items[0] as ToolItem).result).toBeNull();
  });

  it("preserves transcript order across interleaved events", () => {
    const items = pairToolEvents([
      env(1, { type: "message", role: "assistant", text: "starting" }),
      env(2, { type: "tool_call", id: "t1", name: "bash", input: {} }),
      env(3, {
        type: "cost",
        model: "claude",
        input_tokens: 10,
        output_tokens: 5,
        cost_usd: 0.01,
      }),
      env(4, {
        type: "tool_result",
        id: "t1",
        output: "done",
        is_error: false,
      }),
      env(5, { type: "message", role: "assistant", text: "finished" }),
    ]);

    expect(items.map((i) => i.kind)).toEqual([
      "message",
      "tool",
      "cost",
      "message",
    ]);
    expect((items[1] as ToolItem).result?.output).toBe("done");
  });
});
