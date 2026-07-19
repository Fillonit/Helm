import {
  useEffect,
  useId,
  useRef,
  type InputHTMLAttributes,
  type ReactNode,
} from "react";

const FOCUSABLE =
  'a[href], button:not([disabled]), input, textarea, select, [tabindex]:not([tabindex="-1"])';

/**
 * Modal shell: fixed centered panel over a dimming scrim. Escape or a scrim
 * click closes it; focus moves to the first field on open, is trapped within
 * the panel (Tab/Shift+Tab wrap), and is restored to the triggering element on
 * close. Enter animation is scale-from-0.97 + fade (reduced-motion gated).
 */
export function Dialog({
  title,
  onClose,
  children,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
}): JSX.Element {
  const panelRef = useRef<HTMLDivElement>(null);
  const titleId = useId();

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
        return;
      }
      if (e.key !== "Tab") return;
      const panel = panelRef.current;
      if (!panel) return;
      const items = Array.from(
        panel.querySelectorAll<HTMLElement>(FOCUSABLE),
      ).filter((el) => el.offsetParent !== null);
      if (items.length === 0) return;
      const first = items[0];
      const last = items[items.length - 1];
      const active = document.activeElement;
      if (e.shiftKey && active === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && active === last) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    const previouslyFocused = document.activeElement as HTMLElement | null;
    const first = panelRef.current?.querySelector<HTMLElement>(FOCUSABLE);
    first?.focus();
    return () => {
      if (previouslyFocused?.isConnected) previouslyFocused.focus();
    };
  }, []);

  return (
    <div
      className="scrim-in fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-[2px]"
      onMouseDown={onClose}
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="dialog-in w-[380px] max-w-[calc(100vw-32px)] rounded-[var(--r-lg)] border border-line bg-card p-5 shadow-[var(--shadow-pop),inset_0_1px_0_var(--hl)]"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <h2 id={titleId} className="mb-4 text-[15px] font-semibold text-ink">
          {title}
        </h2>
        {children}
      </div>
    </div>
  );
}

type FieldProps = InputHTMLAttributes<HTMLInputElement> & {
  label: string;
  error?: string;
};

/** Labelled text input with inline error text below the field. */
export function TextField({
  label,
  error,
  className = "",
  ...rest
}: FieldProps): JSX.Element {
  const id = useId();
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-[11px] font-medium text-ink-2">
        {label}
      </label>
      <input
        id={id}
        className={`h-8 select-text rounded-[var(--r)] border bg-panel px-2.5 text-[13px] text-ink shadow-[inset_0_1px_0_var(--hl)] transition-colors placeholder:text-ink-3 focus:border-accent ${
          error ? "border-[var(--status-error)]" : "border-line"
        } ${className}`}
        aria-invalid={error ? true : undefined}
        {...rest}
      />
      {error ? (
        <span className="text-[12px] text-[var(--status-error)]">{error}</span>
      ) : null}
    </div>
  );
}
