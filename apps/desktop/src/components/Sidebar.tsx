import { Plus, Settings } from "lucide-react";
import type { ReactNode } from "react";
import { StatusDot } from "./ui/StatusDot";
import { useWorkspaces } from "../stores/workspaces";
import { sidebarState, useSessions } from "../stores/sessions";
import { useDaemon } from "../stores/daemon";
import { toggleMaximize } from "../lib/window";
import type { Session, SessionState, Workspace } from "../lib/protocol";

function IconButton({
  label,
  onClick,
  children,
}: {
  label: string;
  onClick: () => void;
  children: ReactNode;
}): JSX.Element {
  return (
    <button
      type="button"
      aria-label={label}
      onClick={onClick}
      className="flex size-6 shrink-0 items-center justify-center rounded-[var(--r-sm)] text-ink-4 transition-colors hover:bg-card hover:text-ink-2"
    >
      {children}
    </button>
  );
}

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

function GroupHeader({
  label,
  actionLabel,
  onAction,
}: {
  label: string;
  actionLabel: string;
  onAction: () => void;
}): JSX.Element {
  return (
    <div className="group/head flex items-center justify-between px-2 pb-1.5 pt-3">
      <span className="min-w-0 truncate text-[10.5px] font-semibold uppercase tracking-[0.09em] text-ink-4">
        {label}
      </span>
      <span className="opacity-0 transition-opacity group-hover/head:opacity-100">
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
}: {
  onAddProject: () => void;
  onNewWorkspace: (projectId: number) => void;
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
