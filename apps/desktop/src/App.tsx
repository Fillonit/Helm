import { useEffect, useState, type ReactNode } from "react";
import { Compass } from "lucide-react";
import { Sidebar } from "./components/Sidebar";
import { WorkspaceView } from "./components/WorkspaceView";
import { ChangesPanel } from "./components/ChangesPanel";
import { DaemonBanner } from "./components/DaemonBanner";
import { AddProjectDialog } from "./components/AddProjectDialog";
import { NewWorkspaceDialog } from "./components/NewWorkspaceDialog";
import { Button } from "./components/ui/Button";
import { useWorkspaces } from "./stores/workspaces";
import { useSessions } from "./stores/sessions";
import { useDaemon } from "./stores/daemon";
import { daemonStatus, listSessions } from "./lib/client";

type DialogState =
  { kind: "project" } | { kind: "workspace"; projectId: number } | null;

function EmptyState({
  icon,
  title,
  action,
}: {
  icon?: ReactNode;
  title: string;
  action?: ReactNode;
}): JSX.Element {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 px-6 text-center">
      {icon}
      <p className="text-[13px] text-ink-3">{title}</p>
      {action}
    </div>
  );
}

export default function App(): JSX.Element {
  const projects = useWorkspaces((s) => s.projects);
  const workspacesByProject = useWorkspaces((s) => s.workspacesByProject);
  const selectedWorkspaceId = useWorkspaces((s) => s.selectedWorkspaceId);
  const changesPanelCollapsed = useWorkspaces((s) => s.changesPanelCollapsed);
  const [dialog, setDialog] = useState<DialogState>(null);

  useEffect(() => {
    let mounted = true;
    void (async () => {
      // `helm://daemon` events (via attachEventStream) drive up/down; this only
      // records the daemon version for display.
      const version = await daemonStatus().catch(() => null);
      if (mounted && version) useDaemon.getState().setVersion(version);
      await useWorkspaces.getState().loadProjects();
      const all = Object.values(
        useWorkspaces.getState().workspacesByProject,
      ).flat();
      const sessions = await Promise.all(
        all.map((w) => listSessions(w.id).catch(() => [])),
      );
      useSessions.getState().setSessions(sessions.flat());
    })();
    return () => {
      mounted = false;
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "n") {
        e.preventDefault();
        if (dialog) return;
        if (projects.length === 0) {
          setDialog({ kind: "project" });
          return;
        }
        const selectedProjectId = Object.values(workspacesByProject)
          .flat()
          .find((w) => w.id === selectedWorkspaceId)?.project_id;
        setDialog({
          kind: "workspace",
          projectId: selectedProjectId ?? projects[0].id,
        });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dialog, projects, workspacesByProject, selectedWorkspaceId]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (
        (e.metaKey || e.ctrlKey) &&
        e.shiftKey &&
        e.key.toLowerCase() === "c"
      ) {
        e.preventDefault();
        useWorkspaces.getState().toggleChangesPanel();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const selectedWorkspace = Object.values(workspacesByProject)
    .flat()
    .find((w) => w.id === selectedWorkspaceId);

  let main: ReactNode;
  if (projects.length === 0) {
    main = (
      <EmptyState
        icon={<Compass size={24} strokeWidth={1.75} className="text-ink-3" />}
        title="No projects yet"
        action={
          <Button
            variant="primary"
            onClick={() => setDialog({ kind: "project" })}
          >
            Add project
          </Button>
        }
      />
    );
  } else if (!selectedWorkspace) {
    main = <EmptyState title="Select a workspace" />;
  } else {
    main = <WorkspaceView workspace={selectedWorkspace} />;
  }

  return (
    <div className="flex h-screen">
      <Sidebar
        onAddProject={() => setDialog({ kind: "project" })}
        onNewWorkspace={(projectId) =>
          setDialog({ kind: "workspace", projectId })
        }
      />
      <main className="flex min-w-0 flex-1 flex-col bg-bg">
        <div className="titlebar-drag h-[38px] shrink-0" />
        <DaemonBanner />
        <div className="min-h-0 flex-1">{main}</div>
      </main>
      {selectedWorkspace && !changesPanelCollapsed ? (
        <ChangesPanel workspaceId={selectedWorkspace.id} />
      ) : null}
      {dialog?.kind === "project" ? (
        <AddProjectDialog onClose={() => setDialog(null)} />
      ) : null}
      {dialog?.kind === "workspace" ? (
        <NewWorkspaceDialog
          projectId={dialog.projectId}
          onClose={() => setDialog(null)}
        />
      ) : null}
    </div>
  );
}
