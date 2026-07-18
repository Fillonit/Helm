import type { MessageItem } from "./toolPairing";

/**
 * Renders one `message` transcript event. Assistant prose gets a hairline left
 * rule (no bubble); user messages are a right-aligned raised card; system lines
 * are a centered faint caption.
 */
export function MessageCard({ item }: { item: MessageItem }): JSX.Element {
  if (item.role === "user") {
    return (
      <div className="flex justify-end">
        <div className="max-w-[85%] select-text whitespace-pre-wrap rounded-[10px] bg-raised px-3 py-2 text-[13px] text-ink">
          {item.text}
        </div>
      </div>
    );
  }

  if (item.role === "system") {
    return (
      <p className="select-text text-center text-[11px] italic text-ink-3">
        {item.text}
      </p>
    );
  }

  return (
    <div className="select-text whitespace-pre-wrap border-l-2 border-line-subtle pl-3 text-[13px] leading-relaxed text-ink">
      {item.text}
    </div>
  );
}
