import type { CostItem } from "./toolPairing";

function formatTokens(n: number): string {
  if (n < 1000) return String(n);
  return `${(n / 1000).toFixed(1)}k`;
}

/**
 * A hairline-separated centered caption summarising one `cost` event:
 * `"$0.0234 · 1.2k in / 340 out · claude-fable-5"`.
 */
export function CostTick({ item }: { item: CostItem }): JSX.Element {
  return (
    <div className="flex items-center gap-3 px-2">
      <span className="h-px flex-1 bg-line-subtle" aria-hidden />
      <span className="tnum shrink-0 whitespace-nowrap text-[11px] text-ink-3">
        {`$${item.cost_usd.toFixed(4)}`} · {formatTokens(item.input_tokens)} in
        / {formatTokens(item.output_tokens)} out · {item.model}
      </span>
      <span className="h-px flex-1 bg-line-subtle" aria-hidden />
    </div>
  );
}
