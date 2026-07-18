import { Plus, Settings } from "lucide-react";
import type { ReactNode } from "react";
import { StatusDot } from "./ui/StatusDot";
import { useWorkspaces } from "../stores/workspaces";
import { sidebarState, useSessions } from "../stores/sessions";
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
      className="flex size-6 shrink-0 items-center justify-center rounded-md text-ink-3 transition-colors hover:bg-raised hover:text-ink"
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

  return (
    <button
      type="button"
      onClick={onSelect}
      aria-current={selected ? "true" : undefined}
      className={`flex min-h-8 w-full items-center gap-2 px-3 py-1 text-left transition-colors ${
        selected
          ? "bg-raised shadow-[inset_2px_0_0_var(--accent)]"
          : "hover:bg-raised/60"
      }`}
    >
      <StatusDot state={state} />
      {/*
        Name + branch flow in a wrapping row: when both fit, the branch sits
        inline; when the name is long enough that they can't share the row, the
        branch drops to a second line so the (truncating) name keeps the first.
        Pure CSS — no measurement, no layout feedback loop.
      */}
      <span className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-2">
        <span className="min-w-0 truncate text-[13px] text-ink">
          {workspace.name}
        </span>
        <span className="shrink-0 truncate font-mono text-[11px] text-ink-3">
          {workspace.branch}
        </span>
      </span>
      {diff ? (
        <span className="tnum shrink-0 self-center font-mono text-[11px]">
          <span style={{ color: "var(--status-done)" }}>+{diff.additions}</span>{" "}
          <span style={{ color: "var(--status-error)" }}>
            −{diff.deletions}
          </span>
        </span>
      ) : null}
    </button>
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

  return (
    <aside className="flex h-full w-[260px] shrink-0 flex-col border-r border-line bg-surface">
      <div className="titlebar-drag h-[38px] shrink-0" />
      <div className="flex items-center justify-between px-3 pb-2 pt-1">
        <span className="text-[11px] font-medium uppercase tracking-wide text-ink-3">
          Projects
        </span>
        <IconButton label="Add project" onClick={onAddProject}>
          <Plus size={14} strokeWidth={2} />
        </IconButton>
      </div>
      <div className="flex-1 overflow-y-auto pb-4">
        {projects.map((project) => {
          const workspaces = (workspacesByProject[project.id] ?? []).filter(
            (w) => w.status === "active",
          );
          return (
            <section key={project.id}>
              <div className="mt-4 flex items-center justify-between px-3 pb-1">
                <span className="min-w-0 truncate text-[11px] font-medium uppercase tracking-wide text-ink-3">
                  {project.name}
                </span>
                <IconButton
                  label={`New workspace in ${project.name}`}
                  onClick={() => onNewWorkspace(project.id)}
                >
                  <Plus size={14} strokeWidth={2} />
                </IconButton>
              </div>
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
      <div className="shrink-0 border-t border-line-subtle p-1.5">
        <button
          type="button"
          disabled
          aria-label="Settings"
          title="Coming soon"
          className="flex h-8 w-full items-center gap-2 rounded-md px-2.5 text-[13px] text-ink-3 disabled:cursor-default disabled:opacity-70"
        >
          <Settings size={15} strokeWidth={1.75} className="shrink-0" />
          <span>Settings</span>
        </button>
      </div>
    </aside>
  );
}
