import {
  useEffect,
  useId,
  useRef,
  type InputHTMLAttributes,
  type ReactNode,
} from "react";

/**
 * Modal shell: fixed centered panel over a dimming scrim. Escape or a scrim
 * click closes it; focus moves to the first focusable field on open. Enter
 * animation is scale-from-0.97 + fade (gated behind reduced-motion globally).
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
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    const first = panelRef.current?.querySelector<HTMLElement>(
      "input, textarea, button",
    );
    first?.focus();
  }, []);

  return (
    <div
      className="scrim-in fixed inset-0 z-50 flex items-center justify-center bg-black/50"
      onMouseDown={onClose}
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="dialog-in w-[380px] max-w-[calc(100vw-32px)] rounded-[10px] border border-line bg-raised p-5 shadow-[0_8px_24px_rgb(0_0_0/0.5)]"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <h2 id={titleId} className="mb-4 text-[15px] font-medium text-ink">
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
        className={`h-8 select-text rounded-md border bg-surface px-2.5 text-[13px] text-ink placeholder:text-ink-3 ${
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
