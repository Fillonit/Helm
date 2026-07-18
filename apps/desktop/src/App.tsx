import { Button } from "./components/ui/Button";
import { StatusDot } from "./components/ui/StatusDot";
import { Spinner } from "./components/ui/Spinner";

const STATES = [
  "starting",
  "running",
  "waiting_for_input",
  "needs_review",
  "done",
  "errored",
  "interrupted",
] as const;

function Section({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}): JSX.Element {
  return (
    <section className="flex flex-col gap-3 rounded-[10px] border border-line bg-surface p-5">
      <h2 className="text-[15px] font-medium text-ink">{title}</h2>
      {children}
    </section>
  );
}

export default function App(): JSX.Element {
  return (
    <div className="h-full overflow-auto bg-bg p-8">
      <div className="mx-auto flex max-w-3xl flex-col gap-6">
        <header className="flex flex-col gap-1">
          <h1 className="text-[20px] font-semibold text-ink">
            Helm — Design System
          </h1>
          <p className="text-[13px] text-ink-2">
            Precision instrument panel. Phosphor teal accent, hairline borders,
            tabular numerics.
          </p>
        </header>

        <Section title="Type scale">
          <div className="flex flex-col gap-2">
            <span className="text-[20px] font-semibold text-ink">
              View title — 20px
            </span>
            <span className="text-[15px] font-medium text-ink">
              Section heading — 15px
            </span>
            <span className="text-[13px] text-ink">UI default — 13px</span>
            <span className="text-[11px] uppercase tracking-wide text-ink-2">
              Label / badge — 11px
            </span>
            <span className="mono text-ink-3">mono transcript — 12.5px</span>
          </div>
        </Section>

        <Section title="Buttons">
          <div className="flex flex-wrap items-center gap-3">
            <Button variant="primary" size="md">
              Start agent
            </Button>
            <Button variant="ghost" size="md">
              Cancel
            </Button>
            <Button variant="danger" size="md">
              Interrupt
            </Button>
            <Button variant="primary" size="sm">
              Small
            </Button>
            <Button variant="ghost" size="sm">
              Small ghost
            </Button>
            <Button variant="primary" size="md" disabled>
              Disabled
            </Button>
          </div>
        </Section>

        <Section title="Status">
          <div className="flex flex-wrap gap-x-6 gap-y-3">
            {STATES.map((state) => (
              <StatusDot key={state} state={state} withLabel />
            ))}
          </div>
        </Section>

        <Section title="Spinner">
          <div className="flex items-center gap-3">
            <Spinner />
            <span className="text-[13px] text-ink-2">Loading…</span>
          </div>
        </Section>

        <Section title="Mono sample">
          <pre className="mono rounded-md border border-line-subtle bg-raised p-3 text-ink-2">
            <span className="text-ink">$ helm run</span>
            {"\n"}
            <span className="tnum">tokens 12,480 · cost $0.0421 · 1,204ms</span>
          </pre>
        </Section>
      </div>
    </div>
  );
}
