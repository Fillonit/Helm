import { useState } from "react";
import { Check, ChevronRight, Terminal, X } from "lucide-react";
import { Spinner } from "../ui/Spinner";
import type { ToolItem } from "./toolPairing";

function firstLine(input: unknown): string {
  if (input && typeof input === "object" && "command" in input) {
    const command = (input as { command: unknown }).command;
    if (typeof command === "string") return command;
  }
  return JSON.stringify(input);
}

function StatusGlyph({ item }: { item: ToolItem }): JSX.Element {
  if (item.result === null) return <Spinner size={14} />;
  if (item.result.is_error) {
    return (
      <X
        size={14}
        strokeWidth={2.25}
        style={{ color: "var(--status-error)" }}
        aria-label="Failed"
      />
    );
  }
  return (
    <Check
      size={14}
      strokeWidth={2.25}
      style={{ color: "var(--status-done)" }}
      aria-label="Succeeded"
    />
  );
}

/**
 * A collapsible card for one tool invocation (`tool_call` + optional
 * `tool_result`). Collapsed shows the header plus a single ellipsised line of
 * the command; expanding reveals the full input JSON and result output.
 */
export function ToolCard({ item }: { item: ToolItem }): JSX.Element {
  const [open, setOpen] = useState(false);

  return (
    <div className="overflow-hidden rounded-[var(--r-lg)] border border-line bg-card shadow-[var(--shadow-card),inset_0_1px_0_var(--hl)]">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="flex w-full items-center gap-2 px-3 py-2 text-left"
      >
        <ChevronRight
          size={14}
          strokeWidth={2}
          className="shrink-0 text-ink-3 transition-transform duration-150"
          style={{ transform: open ? "rotate(90deg)" : undefined }}
          aria-hidden
        />
        <Terminal
          size={14}
          strokeWidth={2}
          className="shrink-0 text-ink-3"
          aria-hidden
        />
        <span className="shrink-0 font-mono text-[12px] font-semibold text-accent-hover">
          {item.name}
        </span>
        {!open ? (
          <span className="min-w-0 flex-1 truncate font-mono text-[12px] text-ink-2">
            {firstLine(item.input)}
          </span>
        ) : (
          <span className="flex-1" />
        )}
        <span className="flex size-4 shrink-0 items-center justify-center">
          <StatusGlyph item={item} />
        </span>
      </button>

      <div
        className="grid transition-[grid-template-rows] duration-150 ease-out"
        style={{ gridTemplateRows: open ? "1fr" : "0fr" }}
      >
        <div className="min-h-0 overflow-hidden">
          <div className="space-y-2 border-t border-line-subtle px-3 py-2">
            <pre className="mono max-h-64 select-text overflow-auto rounded-md bg-bg p-2 text-[12px] text-ink-2">
              {JSON.stringify(item.input, null, 2)}
            </pre>
            {item.result ? (
              <pre
                className="mono max-h-64 select-text overflow-auto rounded-md bg-bg p-2 text-[12px]"
                style={{
                  color: item.result.is_error
                    ? "var(--status-error)"
                    : "var(--text-secondary)",
                }}
              >
                {item.result.output || "(no output)"}
              </pre>
            ) : null}
          </div>
        </div>
      </div>
    </div>
  );
}
