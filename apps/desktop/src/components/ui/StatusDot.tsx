const COLOR: Record<string, string> = {
  starting: "var(--status-idle)",
  running: "var(--status-running)",
  waiting_for_input: "var(--status-waiting)",
  needs_review: "var(--status-review)",
  done: "var(--status-done)",
  errored: "var(--status-error)",
  interrupted: "var(--status-idle)",
};
const LABEL: Record<string, string> = {
  starting: "Starting",
  running: "Running",
  waiting_for_input: "Waiting on you",
  needs_review: "Needs review",
  done: "Done",
  errored: "Error",
  interrupted: "Interrupted",
};

/** The CSS custom-property reference for a state's status color. */
export function statusColor(state: string): string {
  return COLOR[state] ?? "var(--status-idle)";
}
/** Human-readable label for a session state. */
export function statusLabel(state: string): string {
  return LABEL[state] ?? state;
}

export function StatusDot({
  state,
  withLabel = false,
  decorative = false,
}: {
  state: string;
  withLabel?: boolean;
  /**
   * Render the dot only — no visible label and no `sr-only` text. Use when an
   * adjacent element already names the state (avoids a duplicate for AT).
   */
  decorative?: boolean;
}): JSX.Element {
  const color = COLOR[state] ?? "var(--status-idle)";
  const label = LABEL[state] ?? state;
  // Live states get a soft glow so attention reads at a glance; idle/terminal
  // states stay flat.
  const glow =
    state === "running" ||
    state === "waiting_for_input" ||
    state === "needs_review"
      ? `0 0 8px ${color}`
      : undefined;
  return (
    <span
      className="inline-flex items-center gap-1.5"
      title={decorative ? undefined : label}
    >
      <span
        aria-hidden
        className="size-2 rounded-full shrink-0"
        style={{
          background: color,
          boxShadow: glow,
          animation:
            state === "running"
              ? "pulse-dot 2s ease-in-out infinite"
              : undefined,
        }}
      />
      {withLabel ? (
        <span className="text-[11px] text-ink-2">{label}</span>
      ) : decorative ? null : (
        <span className="sr-only">{label}</span>
      )}
    </span>
  );
}
