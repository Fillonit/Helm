import { RefreshCw, Sparkles, User } from "lucide-react";
import { Markdown } from "./Markdown";
import type { MessageItem } from "./toolPairing";

/**
 * Renders one `message` transcript event. User and assistant messages share an
 * avatar + role-label + prose layout; system lines (e.g. a model/effort switch)
 * render as a compact accent chip rather than loose italic text.
 */
export function MessageCard({
  item,
  workspaceId,
}: {
  item: MessageItem;
  workspaceId: number;
}): JSX.Element {
  if (item.role === "system") {
    return (
      <div className="flex pl-[39px]">
        <span className="chip chip-accent select-text">
          <RefreshCw
            size={12}
            strokeWidth={2}
            className="shrink-0 text-accent"
            aria-hidden
          />
          {item.text}
        </span>
      </div>
    );
  }

  const isUser = item.role === "user";
  return (
    <div className="flex gap-3">
      <span
        aria-hidden
        className={`mt-0.5 grid size-[26px] shrink-0 place-items-center rounded-[7px] ${
          isUser
            ? "border border-line bg-card-2 text-ink-2"
            : "border border-[color-mix(in_srgb,var(--accent)_25%,transparent)] bg-accent-dim text-accent-hover shadow-[inset_0_1px_0_var(--hl)]"
        }`}
      >
        {isUser ? (
          <User size={13} strokeWidth={2} />
        ) : (
          <Sparkles size={13} strokeWidth={2} />
        )}
      </span>
      <div className="min-w-0 pt-px">
        <div
          className={`mb-1 text-[11px] font-semibold tracking-[0.02em] ${
            isUser ? "text-ink-3" : "text-accent"
          }`}
        >
          {isUser ? "You" : "Assistant"}
        </div>
        {isUser ? (
          <div className="select-text whitespace-pre-wrap text-[14px] leading-relaxed text-ink">
            {item.text}
          </div>
        ) : (
          <Markdown text={item.text} workspaceId={workspaceId} />
        )}
      </div>
    </div>
  );
}
