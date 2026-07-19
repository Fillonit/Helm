import { useEffect, useRef, useState } from "react";
import { Check, ChevronDown } from "lucide-react";
import { agentOptions } from "../lib/client";
import type { AgentOptions } from "../lib/protocol";

const DEFAULT_LABEL = "Default";

// Module-level cache keyed by agent, so an agent's options are fetched once and
// shared across every ModelPicker (and StartBlock) mount instead of per render.
// Promises are cached to also dedupe concurrent in-flight requests; a rejection
// is evicted so a later mount can retry.
const optionsCache = new Map<string, Promise<AgentOptions>>();

export function loadAgentOptions(agent: string): Promise<AgentOptions> {
  let pending = optionsCache.get(agent);
  if (!pending) {
    pending = agentOptions(agent).catch((err: unknown) => {
      optionsCache.delete(agent);
      throw err;
    });
    optionsCache.set(agent, pending);
  }
  return pending;
}

/**
 * One compact dropdown (trigger button + raised popover menu) for a single
 * choice. "Default" is always the first item and maps to `null`. Mirrors the
 * popover behaviour in `SessionTabs`: close on outside `mousedown` or `Escape`,
 * restore focus to the trigger on close.
 */
function Dropdown({
  label,
  value,
  options,
  onSelect,
  disabled,
}: {
  label: string;
  value: string | null;
  options: string[];
  onSelect: (value: string | null) => void;
  disabled?: boolean;
}): JSX.Element {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!open) return;
    const onPointer = (e: MouseEvent): void => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === "Escape") setOpen(false);
    };
    window.addEventListener("mousedown", onPointer);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onPointer);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  // Restore focus to the trigger when the menu closes (not on initial mount).
  const wasOpenRef = useRef(false);
  useEffect(() => {
    if (open) {
      wasOpenRef.current = true;
    } else if (wasOpenRef.current) {
      wasOpenRef.current = false;
      triggerRef.current?.focus();
    }
  }, [open]);

  const choose = (next: string | null): void => {
    setOpen(false);
    onSelect(next);
  };

  return (
    <div ref={rootRef} className="relative">
      <button
        ref={triggerRef}
        type="button"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={disabled}
        onClick={() => setOpen((o) => !o)}
        className="flex h-full min-w-[74px] flex-col justify-center px-2.5 py-1 text-left transition-colors hover:bg-white/[0.03] disabled:cursor-default disabled:opacity-40"
      >
        <span className="text-[9px] font-semibold uppercase tracking-[0.08em] text-ink-4">
          {label}
        </span>
        <span className="mt-px flex items-center gap-1.5 font-mono text-[12px] text-ink">
          <span className="min-w-0 truncate">{value ?? DEFAULT_LABEL}</span>
          <ChevronDown
            size={11}
            strokeWidth={2.2}
            className="shrink-0 text-ink-3"
          />
        </span>
      </button>
      {open ? (
        <div
          role="menu"
          aria-label={label}
          className="popover-in absolute left-0 top-[calc(100%+6px)] z-20 min-w-[9rem] rounded-[var(--r-lg)] border border-line bg-card p-1 shadow-[var(--shadow-pop)]"
        >
          {[null, ...options].map((opt) => {
            const selected = opt === value;
            return (
              <button
                key={opt ?? "__default__"}
                type="button"
                role="menuitem"
                onClick={() => choose(opt)}
                className={`flex w-full items-center justify-between gap-2 rounded-[var(--r-sm)] px-2 py-1.5 text-left font-mono text-[12px] transition-colors hover:bg-card-2 ${
                  selected ? "text-ink" : "text-ink-2"
                }`}
              >
                <span className="min-w-0 truncate">{opt ?? DEFAULT_LABEL}</span>
                {selected ? (
                  <Check
                    size={12}
                    strokeWidth={2}
                    className="shrink-0 text-accent"
                  />
                ) : null}
              </button>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}

/**
 * In-chat model + effort picker. Fetches (and module-caches) the agent's
 * `AgentOptions`, then renders a model dropdown and — when the agent exposes
 * efforts — an effort dropdown. Renders nothing for agents with no models
 * (pty/unknown), or before the options have loaded. Selecting "Default" in
 * either dropdown yields `null` for that field.
 */
export function ModelPicker({
  agent,
  model,
  effort,
  onChange,
  disabled,
}: {
  agent: string;
  model: string | null;
  effort: string | null;
  onChange: (model: string | null, effort: string | null) => void;
  disabled?: boolean;
}): JSX.Element | null {
  const [options, setOptions] = useState<AgentOptions | null>(null);

  useEffect(() => {
    let cancelled = false;
    void loadAgentOptions(agent)
      .then((opts) => {
        if (!cancelled) setOptions(opts);
      })
      .catch(() => {
        // loadAgentOptions rethrows to evict its cache entry; swallow here so a
        // daemon hiccup doesn't surface as an unhandled rejection. The picker
        // stays hidden and retries on the next mount.
      });
    return () => {
      cancelled = true;
    };
  }, [agent]);

  if (!options || options.models.length === 0) return null;

  return (
    <div className="flex h-8 items-stretch overflow-hidden rounded-[var(--r)] border border-line bg-panel shadow-[inset_0_1px_0_var(--hl)]">
      <Dropdown
        label="Model"
        value={model}
        options={options.models}
        onSelect={(next) => onChange(next, effort)}
        disabled={disabled}
      />
      {options.efforts.length > 0 ? (
        <>
          <span aria-hidden className="w-px shrink-0 bg-line-subtle" />
          <Dropdown
            label="Effort"
            value={effort}
            options={options.efforts}
            onSelect={(next) => onChange(model, next)}
            disabled={disabled}
          />
        </>
      ) : null}
    </div>
  );
}
