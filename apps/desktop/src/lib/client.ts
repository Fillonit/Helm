import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  CreateProjectInput,
  EventEnvelope,
  FileChange,
  Project,
  Session,
  Workspace,
} from "./protocol";
import { useSessions } from "../stores/sessions";
import { useDaemon } from "../stores/daemon";
import { useWorkspaces } from "../stores/workspaces";

export function listProjects(): Promise<Project[]> {
  return invoke("rpc", {
    method: "project.list",
    params: {},
  }) as Promise<Project[]>;
}

export function createProject(input: CreateProjectInput): Promise<Project> {
  return invoke("rpc", {
    method: "project.create",
    params: input,
  }) as Promise<Project>;
}

export function listWorkspaces(projectId: number): Promise<Workspace[]> {
  return invoke("rpc", {
    method: "workspace.list",
    params: { project_id: projectId },
  }) as Promise<Workspace[]>;
}

export function createWorkspace(
  projectId: number,
  name: string,
): Promise<Workspace> {
  return invoke("rpc", {
    method: "workspace.create",
    params: { project_id: projectId, name },
  }) as Promise<Workspace>;
}

export function archiveWorkspace(id: number): Promise<void> {
  return invoke("rpc", {
    method: "workspace.archive",
    params: { workspace_id: id },
  }) as Promise<void>;
}

export function workspaceChangedFiles(id: number): Promise<FileChange[]> {
  return invoke("rpc", {
    method: "workspace.changed_files",
    params: { workspace_id: id },
  }) as Promise<FileChange[]>;
}

export function listSessions(workspaceId: number): Promise<Session[]> {
  return invoke("rpc", {
    method: "session.list",
    params: { workspace_id: workspaceId },
  }) as Promise<Session[]>;
}

export function startSession(
  workspaceId: number,
  agent: string,
): Promise<Session> {
  return invoke("rpc", {
    method: "session.start",
    params: { workspace_id: workspaceId, agent },
  }) as Promise<Session>;
}

/**
 * Send a line of text to a session. The daemon writes the payload verbatim, so
 * newline ownership lives here: PTY sessions are line-buffered and need a
 * trailing "\n" to submit a line, while structured (stream-json) adapters frame
 * their own input and must receive the text raw. For per-keystroke terminal
 * input use `sendRawToSession`, which never touches the bytes.
 */
export function sendToSession(sessionId: number, text: string): Promise<void> {
  const session = useSessions.getState().sessions[sessionId];
  const payload = session?.adapter === "pty" ? `${text}\n` : text;
  return invoke("rpc", {
    method: "session.send",
    params: { session_id: sessionId, text: payload },
  }) as Promise<void>;
}

/**
 * Send raw bytes to a session verbatim — no newline handling. Used by the PTY
 * terminal pane, where xterm keystrokes (including control codes) must reach the
 * child process exactly as typed.
 */
export function sendRawToSession(
  sessionId: number,
  data: string,
): Promise<void> {
  return invoke("rpc", {
    method: "session.send",
    params: { session_id: sessionId, text: data },
  }) as Promise<void>;
}

export function interruptSession(sessionId: number): Promise<void> {
  return invoke("rpc", {
    method: "session.interrupt",
    params: { session_id: sessionId },
  }) as Promise<void>;
}

export function sessionEvents(
  sessionId: number,
  afterSeq: number,
): Promise<EventEnvelope[]> {
  return invoke("rpc", {
    method: "session.events",
    params: { session_id: sessionId, after_seq: afterSeq },
  }) as Promise<EventEnvelope[]>;
}

export function daemonStatus(): Promise<string> {
  return invoke("daemon_status") as Promise<string>;
}

const CHANGES_DEBOUNCE_MS = 2000;

/**
 * Subscribe once (from main.tsx) to the daemon's Tauri event streams. Routes
 * `helm://event` envelopes into the sessions store, mirrors `helm://daemon`
 * transitions into the daemon store, and — on reconnect (`"up"`) — re-hydrates
 * every live session buffer to catch up on events missed while disconnected.
 * Session events also debounce a changed-files refresh for the owning workspace
 * (one fetch feeds both the sidebar diff-stat pill and the Changes panel).
 * Returns a teardown function that detaches both listeners.
 */
export async function attachEventStream(): Promise<() => void> {
  const changesTimers = new Map<number, ReturnType<typeof setTimeout>>();

  const scheduleRefresh = (workspaceId: number): void => {
    const existing = changesTimers.get(workspaceId);
    if (existing) clearTimeout(existing);
    changesTimers.set(
      workspaceId,
      setTimeout(() => {
        changesTimers.delete(workspaceId);
        void useWorkspaces.getState().refreshChangedFiles(workspaceId);
      }, CHANGES_DEBOUNCE_MS),
    );
  };

  const unlistenEvent = await listen<EventEnvelope>("helm://event", (e) => {
    const env = e.payload;
    useSessions.getState().ingest(env);
    const workspaceId =
      useSessions.getState().sessions[env.session_id]?.workspace_id;
    if (workspaceId !== undefined) scheduleRefresh(workspaceId);
  });

  const unlistenDaemon = await listen<string>("helm://daemon", (e) => {
    const status = e.payload === "up" ? "up" : "down";
    useDaemon.getState().setStatus(status);
    if (status === "up") {
      const { sessions, hydrate } = useSessions.getState();
      for (const id of Object.keys(sessions)) void hydrate(Number(id));
    }
  });

  return () => {
    unlistenEvent();
    unlistenDaemon();
    for (const timer of changesTimers.values()) clearTimeout(timer);
    changesTimers.clear();
  };
}
