import { useEffect, useRef, useState } from "react";
import { MessageSquare, Plus, Terminal, X } from "lucide-react";
import { StatusDot } from "./ui/StatusDot";
import type { Session } from "../lib/protocol";

interface NewTabOption {
  agent: string;
  name: string;
  adapter: Session["adapter"];
  description: string;
}

const NEW_TAB_OPTIONS: NewTabOption[] = [
  {
    agent: "claude",
    name: "Claude",
    adapter: "structured",
    description: "stream-json agent",
  },
  {
    agent: "codex",
    name: "Codex",
    adapter: "structured",
    description: "stream-json agent",
  },
  {
    agent: "shell",
    name: "Terminal",
    adapter: "pty",
    description: "your shell in this worktree",
  },
];

/** Lucide icon for a session kind: chat bubble for structured, prompt for PTY. */
function kindIcon(adapter: Session["adapter"]): typeof MessageSquare {
  return adapter === "pty" ? Terminal : MessageSquare;
}

/**
 * Superset-style tab strip for a workspace's concurrent sessions: one tab per
 * open session (kind icon, agent label, live status dot), an active underline,
 * and a `Plus` menu that starts a new Claude / Codex / Terminal tab. Keyboard:
 * ⌘1-9 selects tab N, ⌘T toggles the new-tab menu.
 */
export function SessionTabs({
  sessions,
  activeId,
  unread,
  onSelect,
  onStart,
  onClose,
}: {
  sessions: Session[];
  activeId: number | undefined;
  unread: Set<number>;
  onSelect: (sessionId: number) => void;
  onStart: (agent: string) => void;
  onClose: (sessionId: number) => void;
}): JSX.Element {
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  // Latest values behind refs so the keydown listener subscribes once instead
  // of re-attaching on every render / session-set change.
  const sessionsRef = useRef(sessions);
  sessionsRef.current = sessions;
  const onSelectRef = useRef(onSelect);
  onSelectRef.current = onSelect;

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey) return;
      if (e.key.toLowerCase() === "t") {
        e.preventDefault();
        setMenuOpen((open) => !open);
        return;
      }
      const list = sessionsRef.current;
      const n = Number(e.key);
      if (Number.isInteger(n) && n >= 1 && n <= 9 && n <= list.length) {
        e.preventDefault();
        onSelectRef.current(list[n - 1].id);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (!menuOpen) return;
    const onPointer = (e: MouseEvent): void => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === "Escape") setMenuOpen(false);
    };
    window.addEventListener("mousedown", onPointer);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onPointer);
      window.removeEventListener("keydown", onKey);
    };
  }, [menuOpen]);

  // Restore focus to the trigger when the menu closes (not on initial mount).
  const wasOpenRef = useRef(false);
  useEffect(() => {
    if (menuOpen) {
      wasOpenRef.current = true;
    } else if (wasOpenRef.current) {
      wasOpenRef.current = false;
      triggerRef.current?.focus();
    }
  }, [menuOpen]);

  return (
    <div className="flex h-8 shrink-0 items-stretch border-b border-line-subtle">
      <div
        role="tablist"
        aria-label="Sessions"
        className="flex min-w-0 flex-1 items-stretch overflow-x-auto"
      >
        {sessions.map((session) => {
          const Icon = kindIcon(session.adapter);
          const active = session.id === activeId;
          return (
            <div
              key={session.id}
              className="group/tab relative flex shrink-0 items-stretch"
            >
              <button
                type="button"
                role="tab"
                aria-selected={active}
                onClick={() => onSelect(session.id)}
                className={`relative flex max-w-[168px] items-center gap-1.5 py-2 pl-3 pr-7 text-[13px] transition-colors ${
                  active ? "text-ink" : "text-ink-3 hover:text-ink-2"
                }`}
              >
                <Icon size={14} strokeWidth={2} className="shrink-0" />
                <span className="min-w-0 truncate">{session.agent}</span>
                <StatusDot state={session.state} />
                {!active && unread.has(session.id) ? (
                  <span
                    className="size-1.5 shrink-0 rounded-full bg-accent"
                    title="New activity"
                  >
                    <span className="sr-only">New activity</span>
                  </span>
                ) : null}
                {active ? (
                  <span
                    aria-hidden
                    className="absolute inset-x-2.5 bottom-0 h-0.5 rounded-t bg-accent shadow-[0_0_10px_var(--accent)]"
                  />
                ) : null}
              </button>
              <button
                type="button"
                aria-label={`Close ${session.agent} tab`}
                onClick={(e) => {
                  e.stopPropagation();
                  onClose(session.id);
                }}
                className={`absolute right-1 top-1/2 grid size-4 -translate-y-1/2 place-items-center rounded-[var(--r-sm)] text-ink-4 opacity-0 transition-all hover:bg-card hover:text-ink group-hover/tab:pointer-events-auto group-hover/tab:opacity-100 ${
                  active
                    ? "pointer-events-auto opacity-100"
                    : "pointer-events-none"
                }`}
              >
                <X size={12} strokeWidth={2.25} aria-hidden />
              </button>
            </div>
          );
        })}
      </div>
      <div ref={menuRef} className="relative flex shrink-0 items-center">
        <button
          ref={triggerRef}
          type="button"
          aria-label="New tab"
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          onClick={() => setMenuOpen((open) => !open)}
          className="flex size-8 items-center justify-center text-ink-3 transition-colors hover:text-ink"
        >
          <Plus size={16} strokeWidth={2} />
        </button>
        {menuOpen ? (
          <div
            role="menu"
            className="popover-in absolute right-1 top-8 z-20 w-56 rounded-[var(--r-lg)] border border-line bg-card p-1 shadow-[var(--shadow-pop)]"
          >
            {NEW_TAB_OPTIONS.map((option) => {
              const Icon = kindIcon(option.adapter);
              return (
                <button
                  key={option.agent}
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    setMenuOpen(false);
                    onStart(option.agent);
                  }}
                  className="flex w-full items-center gap-2.5 rounded-[var(--r-sm)] px-2 py-1.5 text-left transition-colors hover:bg-card-2"
                >
                  <Icon
                    size={14}
                    strokeWidth={2}
                    className="shrink-0 text-ink-2"
                  />
                  <span className="flex min-w-0 flex-col">
                    <span className="text-[13px] text-ink">{option.name}</span>
                    <span className="text-[11px] text-ink-3">
                      {option.description}
                    </span>
                  </span>
                </button>
              );
            })}
          </div>
        ) : null}
      </div>
    </div>
  );
}
