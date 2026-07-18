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

export function StatusDot({
  state,
  withLabel = false,
}: {
  state: string;
  withLabel?: boolean;
}): JSX.Element {
  const color = COLOR[state] ?? "var(--status-idle)";
  return (
    <span
      className="inline-flex items-center gap-1.5"
      title={LABEL[state] ?? state}
    >
      <span
        aria-hidden
        className="size-2 rounded-full shrink-0"
        style={{
          background: color,
          animation:
            state === "running"
              ? "pulse-dot 2s ease-in-out infinite"
              : undefined,
        }}
      />
      {withLabel ? (
        <span className="text-[11px] text-ink-2">{LABEL[state] ?? state}</span>
      ) : (
        <span className="sr-only">{LABEL[state] ?? state}</span>
      )}
    </span>
  );
}
