import { MoreHorizontal, Pencil, Plus, Settings, Trash2 } from "lucide-react";
import { forwardRef, useEffect, useRef, useState, type ReactNode } from "react";
import { StatusDot } from "./ui/StatusDot";
import { useWorkspaces } from "../stores/workspaces";
import { sidebarState, useSessions } from "../stores/sessions";
import { useDaemon } from "../stores/daemon";
import { toggleMaximize } from "../lib/window";
import type {
  Project,
  Session,
  SessionState,
  Workspace,
} from "../lib/protocol";

const IconButton = forwardRef<
  HTMLButtonElement,
  {
    label: string;
    onClick: () => void;
    children: ReactNode;
  }
>(function IconButton({ label, onClick, children }, ref): JSX.Element {
  return (
    <button
      ref={ref}
      type="button"
      aria-label={label}
      onClick={onClick}
      className="flex size-6 shrink-0 items-center justify-center rounded-[var(--r-sm)] text-ink-4 transition-colors hover:bg-card hover:text-ink-2"
    >
      {children}
    </button>
  );
});

function workspaceSessionState(
  sessions: Record<number, Session>,
  workspaceId: number,
): string {
  const states: SessionState[] = Object.values(sessions)
    .filter((s) => s.workspace_id === workspaceId)
    .sort((a, b) => a.id - b.id)
    .map((s) => s.state);
  return sidebarState(states);
}

// Rows for a settled/terminal state read quieter than live ones.
const DIM_STATES = new Set(["done", "interrupted", "starting"]);

function WorkspaceRow({
  workspace,
  selected,
  onSelect,
}: {
  workspace: Workspace;
  selected: boolean;
  onSelect: () => void;
}): JSX.Element {
  const sessions = useSessions((s) => s.sessions);
  const diff = useWorkspaces((s) => s.diffStats[workspace.id]);
  const state = workspaceSessionState(sessions, workspace.id);
  const dim = !selected && DIM_STATES.has(state);

  return (
    <button
      type="button"
      onClick={onSelect}
      aria-current={selected ? "true" : undefined}
      className={`relative flex min-h-8 w-full items-center gap-2.5 rounded-[var(--r)] px-2.5 py-1.5 text-left transition-colors ${
        selected
          ? "bg-card shadow-[inset_0_1px_0_var(--hl),0_1px_2px_rgb(0_0_0/0.35)]"
          : "hover:bg-white/[0.03]"
      }`}
    >
      {selected ? (
        <span
          aria-hidden
          className="absolute -left-2 top-1/2 h-[18px] w-[3px] -translate-y-1/2 rounded-r-[3px] bg-accent shadow-[0_0_10px_var(--accent)]"
        />
      ) : null}
      <StatusDot state={state} />
      {/*
        Name + branch flow in a wrapping row: when both fit, the branch sits
        inline; when the name is long enough that they can't share the row, the
        branch drops to a second line so the (truncating) name keeps the first.
        Pure CSS — no measurement, no layout feedback loop.
      */}
      <span className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-2">
        <span
          className={`min-w-0 truncate text-[13px] ${
            dim ? "font-normal text-ink-2" : "font-medium text-ink"
          }`}
        >
          {workspace.name}
        </span>
        <span className="shrink-0 truncate font-mono text-[10.5px] text-ink-4">
          {workspace.branch}
        </span>
      </span>
      {diff ? (
        <span className="tnum shrink-0 self-center font-mono text-[10.5px]">
          <span style={{ color: "var(--status-done)" }}>+{diff.additions}</span>{" "}
          <span style={{ color: "var(--status-error)" }}>
            −{diff.deletions}
          </span>
        </span>
      ) : null}
    </button>
  );
}

/** Hover-revealed ⋯ menu on a project header: Edit / Delete. */
function ProjectMenu({
  name,
  onEdit,
  onDelete,
}: {
  name: string;
  onEdit: () => void;
  onDelete: () => void;
}): JSX.Element {
  const [open, setOpen] = useState(false);
  // Fixed-position anchor for the menu, computed from the trigger's rect on open
  // so the popover escapes the sidebar's `overflow-y-auto` scroll container
  // (an absolute menu is clipped for projects near the list bottom).
  const [pos, setPos] = useState<{ top: number; right: number } | null>(null);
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

  const toggle = (): void => {
    if (!open && triggerRef.current) {
      const rect = triggerRef.current.getBoundingClientRect();
      setPos({ top: rect.bottom + 4, right: window.innerWidth - rect.right });
    }
    setOpen((o) => !o);
  };

  const choose = (fn: () => void): void => {
    setOpen(false);
    fn();
  };

  return (
    <div ref={rootRef} className="relative">
      <IconButton ref={triggerRef} label={`${name} options`} onClick={toggle}>
        <MoreHorizontal size={13} strokeWidth={2} />
      </IconButton>
      {open && pos ? (
        <div
          role="menu"
          style={{ top: pos.top, right: pos.right }}
          className="popover-in fixed z-50 w-40 rounded-[var(--r-lg)] border border-line bg-card p-1 shadow-[var(--shadow-pop)]"
        >
          <button
            type="button"
            role="menuitem"
            onClick={() => choose(onEdit)}
            className="flex w-full items-center gap-2.5 rounded-[var(--r-sm)] px-2 py-1.5 text-left text-[13px] text-ink-2 transition-colors hover:bg-card-2 hover:text-ink"
          >
            <Pencil size={13} strokeWidth={2} className="shrink-0 text-ink-3" />
            Edit project
          </button>
          <button
            type="button"
            role="menuitem"
            onClick={() => choose(onDelete)}
            className="flex w-full items-center gap-2.5 rounded-[var(--r-sm)] px-2 py-1.5 text-left text-[13px] text-[var(--status-error)] transition-colors hover:bg-[color-mix(in_srgb,var(--status-error)_12%,transparent)]"
          >
            <Trash2 size={13} strokeWidth={2} className="shrink-0" />
            Delete project
          </button>
        </div>
      ) : null}
    </div>
  );
}

function GroupHeader({
  label,
  actionLabel,
  onAction,
  onEdit,
  onDelete,
}: {
  label: string;
  actionLabel: string;
  onAction: () => void;
  onEdit?: () => void;
  onDelete?: () => void;
}): JSX.Element {
  return (
    <div className="group/head flex items-center justify-between px-2 pb-1.5 pt-3">
      <span className="min-w-0 truncate text-[10.5px] font-semibold uppercase tracking-[0.09em] text-ink-4">
        {label}
      </span>
      <span className="flex items-center gap-0.5 opacity-0 transition-opacity group-hover/head:opacity-100">
        {onEdit && onDelete ? (
          <ProjectMenu name={label} onEdit={onEdit} onDelete={onDelete} />
        ) : null}
        <IconButton label={actionLabel} onClick={onAction}>
          <Plus size={13} strokeWidth={2} />
        </IconButton>
      </span>
    </div>
  );
}

export function Sidebar({
  onAddProject,
  onNewWorkspace,
  onEditProject,
  onDeleteProject,
}: {
  onAddProject: () => void;
  onNewWorkspace: (projectId: number) => void;
  onEditProject: (project: Project) => void;
  onDeleteProject: (project: Project) => void;
}): JSX.Element {
  const projects = useWorkspaces((s) => s.projects);
  const workspacesByProject = useWorkspaces((s) => s.workspacesByProject);
  const selectedWorkspaceId = useWorkspaces((s) => s.selectedWorkspaceId);
  const select = useWorkspaces((s) => s.select);
  const version = useDaemon((s) => s.version);

  return (
    <aside className="flex h-full w-[248px] shrink-0 flex-col border-r border-line-subtle bg-sidebar shadow-[inset_0_1px_0_var(--hl)]">
      <div
        className="titlebar-drag h-[38px] shrink-0"
        onDoubleClick={toggleMaximize}
      />
      <div className="flex items-center justify-between px-4 pb-1 pt-1">
        <span className="text-[10.5px] font-semibold uppercase tracking-[0.09em] text-ink-4">
          Projects
        </span>
        <IconButton label="Add project" onClick={onAddProject}>
          <Plus size={13} strokeWidth={2} />
        </IconButton>
      </div>
      <div className="flex-1 overflow-y-auto px-2.5 pb-4">
        {projects.map((project) => {
          const workspaces = (workspacesByProject[project.id] ?? []).filter(
            (w) => w.status === "active",
          );
          return (
            <section key={project.id}>
              <GroupHeader
                label={project.name}
                actionLabel={`New workspace in ${project.name}`}
                onAction={() => onNewWorkspace(project.id)}
                onEdit={() => onEditProject(project)}
                onDelete={() => onDeleteProject(project)}
              />
              {workspaces.map((workspace) => (
                <WorkspaceRow
                  key={workspace.id}
                  workspace={workspace}
                  selected={workspace.id === selectedWorkspaceId}
                  onSelect={() => select(workspace.id)}
                />
              ))}
            </section>
          );
        })}
      </div>
      <div className="flex shrink-0 items-center gap-2 border-t border-line-subtle px-4 py-2.5">
        <button
          type="button"
          disabled
          aria-label="Settings"
          title="Coming soon"
          className="flex items-center gap-2 text-[12px] text-ink-3 disabled:cursor-default"
        >
          <Settings size={14} strokeWidth={1.75} className="shrink-0" />
          <span>Settings</span>
        </button>
        {version ? (
          <span className="ml-auto font-mono text-[10.5px] text-ink-4">
            helmd {version}
          </span>
        ) : null}
      </div>
    </aside>
  );
}
