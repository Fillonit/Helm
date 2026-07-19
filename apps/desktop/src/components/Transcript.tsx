import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowDown } from "lucide-react";
import { MessageCard } from "./cards/MessageCard";
import { ToolCard } from "./cards/ToolCard";
import { CostTick } from "./cards/CostTick";
import { StatusDot } from "./ui/StatusDot";
import { pairToolEvents, type TranscriptItem } from "./cards/toolPairing";
import type { EventEnvelope, SessionState } from "../lib/protocol";

const STICK_THRESHOLD_PX = 80;
const STAGGER_MS = 30;
const STAGGER_CAP = 10;

const STATUS_LABEL: Record<string, string> = {
  starting: "Starting…",
  running: "Running…",
  waiting_for_input: "Waiting for input",
  needs_review: "Needs review",
  done: "Done",
  errored: "Error",
  interrupted: "Interrupted",
};

function renderItem(item: TranscriptItem, workspaceId: number): JSX.Element {
  switch (item.kind) {
    case "message":
      return <MessageCard item={item} workspaceId={workspaceId} />;
    case "tool":
      return <ToolCard item={item} />;
    case "cost":
      return <CostTick item={item} />;
    case "status": {
      const errored = item.state === "errored";
      return (
        <div className="flex items-center justify-center gap-2 px-2 py-0.5">
          <span className="h-px flex-1 bg-line-subtle" aria-hidden />
          <span
            className="inline-flex shrink-0 items-center gap-1.5 text-[11px]"
            style={{ color: errored ? "var(--status-error)" : undefined }}
          >
            {item.state === "running" ? (
              <StatusDot state="running" decorative />
            ) : null}
            <span className={errored ? undefined : "text-ink-3"}>
              {STATUS_LABEL[item.state] ?? item.state}
            </span>
          </span>
          <span className="h-px flex-1 bg-line-subtle" aria-hidden />
        </div>
      );
    }
  }
}

/**
 * Scrollable, centered transcript column. Auto-follows the tail while the user
 * is near the bottom; if they scroll up past a threshold it stops following and
 * offers a "Jump to latest" pill. Newly appended cards fade+rise with a capped
 * 30ms stagger so a hydrate batch settles quickly instead of cascading.
 */
export function Transcript({
  events,
  state,
  workspaceId,
}: {
  events: EventEnvelope[];
  state?: SessionState;
  workspaceId: number;
}): JSX.Element {
  const scrollRef = useRef<HTMLDivElement>(null);
  const [atBottom, setAtBottom] = useState(true);
  // Status transitions are ambient (shown in the workspace header), not thread
  // content — rendering a divider per transition buries the actual
  // conversation. Keep only the messages, tool cards, and cost ticks; surface
  // "working" as a single live footer below instead.
  const items = pairToolEvents(events).filter((item) => item.kind !== "status");

  // Index from which items are "new" this render, for stagger timing.
  const prevCountRef = useRef(0);
  const newFrom = prevCountRef.current;

  const scrollToBottom = (): void => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  };

  useLayoutEffect(() => {
    if (atBottom) scrollToBottom();
    prevCountRef.current = items.length;
  });

  const onScroll = (): void => {
    const el = scrollRef.current;
    if (!el) return;
    const distance = el.scrollHeight - el.scrollTop - el.clientHeight;
    setAtBottom(distance <= STICK_THRESHOLD_PX);
  };

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const raf = requestAnimationFrame(scrollToBottom);
    return () => cancelAnimationFrame(raf);
  }, []);

  return (
    <div className="relative min-h-0 flex-1">
      <div
        ref={scrollRef}
        onScroll={onScroll}
        className="h-full overflow-y-auto bg-canvas px-4 py-4"
      >
        <div className="mx-auto flex max-w-[700px] flex-col gap-5">
          {items.map((item, index) => {
            const delay =
              index >= newFrom && index - newFrom < STAGGER_CAP
                ? (index - newFrom) * STAGGER_MS
                : 0;
            return (
              <div
                key={item.seq}
                className="card-in"
                style={{ animationDelay: `${delay}ms` }}
              >
                {renderItem(item, workspaceId)}
              </div>
            );
          })}
          {state === "running" ? (
            <div className="flex items-center gap-2 pl-[39px] text-[12px] text-ink-3">
              <StatusDot state="running" decorative />
              <span>Working…</span>
            </div>
          ) : null}
        </div>
      </div>

      {!atBottom ? (
        <button
          type="button"
          onClick={() => {
            setAtBottom(true);
            scrollToBottom();
          }}
          className="card-in absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-1.5 rounded-full border border-line bg-raised px-3 py-1.5 text-[11px] text-ink-2 shadow-[0_8px_24px_rgb(0_0_0/0.5)] hover:text-ink"
        >
          Jump to latest
          <ArrowDown size={12} strokeWidth={2} aria-hidden />
        </button>
      ) : null}
    </div>
  );
}
