import { useDaemon } from "../stores/daemon";

/** Slim amber strip shown under the titlebar while the daemon is unreachable. */
export function DaemonBanner(): JSX.Element | null {
  const status = useDaemon((s) => s.status);
  if (status !== "down") return null;
  return (
    <div
      role="status"
      className="flex h-7 shrink-0 items-center gap-2 border-b border-line-subtle px-4 text-[12px] text-[var(--status-waiting)]"
      style={{
        background:
          "color-mix(in srgb, var(--status-waiting) 12%, transparent)",
      }}
    >
      <span
        aria-hidden
        className="size-1.5 rounded-full"
        style={{
          background: "var(--status-waiting)",
          animation: "pulse-dot 2s ease-in-out infinite",
        }}
      />
      Reconnecting to helmd…
    </div>
  );
}
