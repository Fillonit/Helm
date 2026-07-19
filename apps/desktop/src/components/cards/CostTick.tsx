import type { CostItem } from "./toolPairing";

function formatTokens(n: number): string {
  if (n < 1000) return String(n);
  return `${(n / 1000).toFixed(1)}k`;
}

/**
 * A designed metadata chip summarising one `cost` event:
 * `"$0.0234 · 1.2k in · 340 out · claude-fable-5"` — the cost in the success
 * hue, the model in accent, tabular figures throughout. Agents that report no
 * per-turn cost (e.g. Codex, `cost_usd: 0`) drop the `$…` segment entirely so
 * the chip never shows a misleading `$0.0000`.
 */
export function CostTick({ item }: { item: CostItem }): JSX.Element {
  const hasCost = item.cost_usd > 0;
  return (
    <div className="flex pl-[39px]">
      <span className="chip select-text">
        {hasCost ? (
          <>
            <span className="cost">{`$${item.cost_usd.toFixed(4)}`}</span>
            <span className="sep">·</span>
          </>
        ) : null}
        {formatTokens(item.input_tokens)} in
        <span className="sep">·</span>
        {formatTokens(item.output_tokens)} out
        <span className="sep">·</span>
        <span className="mdl">{item.model}</span>
      </span>
    </div>
  );
}
