import type { EventEnvelope, SessionState } from "../../lib/protocol";

export interface ToolItem {
  kind: "tool";
  seq: number;
  id: string;
  name: string;
  input: unknown;
  result: { output: string; is_error: boolean } | null;
}

export interface MessageItem {
  kind: "message";
  seq: number;
  role: string;
  text: string;
}

export interface CostItem {
  kind: "cost";
  seq: number;
  model: string;
  input_tokens: number;
  output_tokens: number;
  cost_usd: number;
}

export interface StatusItem {
  kind: "status";
  seq: number;
  state: SessionState;
}

export type TranscriptItem = ToolItem | MessageItem | CostItem | StatusItem;

/**
 * Fold a session's ordered event buffer into renderable transcript items.
 * `tool_call` + its matching `tool_result` (paired by `id`) collapse into a
 * single {@link ToolItem}; a call with no result yet stays pending
 * (`result: null`) so the card can show a live spinner. All other event kinds
 * pass through in place, preserving transcript order. Consecutive status events
 * of the same state collapse into one divider (a duplicate `running` while the
 * agent keeps working renders once). `pty_output` events (which shouldn't occur
 * in a structured session) are dropped.
 */
export function pairToolEvents(events: EventEnvelope[]): TranscriptItem[] {
  const items: TranscriptItem[] = [];
  const toolIndexById = new Map<string, number>();

  for (const { seq, event } of events) {
    switch (event.type) {
      case "message":
        items.push({
          kind: "message",
          seq,
          role: event.role,
          text: event.text,
        });
        break;
      case "tool_call":
        toolIndexById.set(event.id, items.length);
        items.push({
          kind: "tool",
          seq,
          id: event.id,
          name: event.name,
          input: event.input,
          result: null,
        });
        break;
      case "tool_result": {
        const index = toolIndexById.get(event.id);
        if (index === undefined) break;
        const tool = items[index] as ToolItem;
        tool.result = { output: event.output, is_error: event.is_error };
        break;
      }
      case "cost":
        items.push({
          kind: "cost",
          seq,
          model: event.model,
          input_tokens: event.input_tokens,
          output_tokens: event.output_tokens,
          cost_usd: event.cost_usd,
        });
        break;
      case "status": {
        const last = items[items.length - 1];
        if (last && last.kind === "status" && last.state === event.state) break;
        items.push({ kind: "status", seq, state: event.state });
        break;
      }
      case "pty_output":
        break;
      case "permission_request":
        // Surfaced via the session state/needs-input UI, not the transcript.
        break;
    }
  }

  return items;
}
