import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AgentOptions,
  CreateProjectInput,
  EventEnvelope,
  FileChange,
  Project,
  Session,
  SlashCommand,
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

export function updateProject(
  projectId: number,
  input: { name: string; base_branch: string; setup_script?: string },
): Promise<Project> {
  return invoke("rpc", {
    method: "project.update",
    params: { project_id: projectId, ...input },
  }) as Promise<Project>;
}

export function deleteProject(projectId: number): Promise<void> {
  return invoke("rpc", {
    method: "project.delete",
    params: { project_id: projectId },
  }) as Promise<void>;
}

export function listWorkspaces(projectId: number): Promise<Workspace[]> {
  return invoke("rpc", {
    method: "workspace.list",
    params: { project_id: projectId },
  }) as Promise<Workspace[]>;
}

export function createWorkspace(
  projectId: number,
  input: { name?: string; branch: string; base_branch: string },
): Promise<Workspace> {
  return invoke("rpc", {
    method: "workspace.create",
    params: { project_id: projectId, ...input },
  }) as Promise<Workspace>;
}

/** List the repo's local branch names, for the base-branch picker. */
export function projectBranches(projectId: number): Promise<string[]> {
  return invoke("rpc", {
    method: "workspace.branches",
    params: { project_id: projectId },
  }) as Promise<string[]>;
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

/** Unified diff text for one changed file (base branch → working tree). */
export function fileDiff(workspaceId: number, path: string): Promise<string> {
  return invoke("rpc", {
    method: "workspace.file_diff",
    params: { workspace_id: workspaceId, path },
  }) as Promise<string>;
}

/** Read a workspace file's contents (relative to the worktree) for the in-app
 * previewer. Rejected server-side for traversal, oversized, or binary files. */
export function readFile(workspaceId: number, path: string): Promise<string> {
  return invoke("rpc", {
    method: "workspace.read_file",
    params: { workspace_id: workspaceId, path },
  }) as Promise<string>;
}

/** List the slash commands and skills available in a workspace, for the
 * composer's autocomplete (custom commands, skills, and built-ins). */
export function workspaceCommands(
  workspaceId: number,
): Promise<SlashCommand[]> {
  return invoke("rpc", {
    method: "workspace.commands",
    params: { workspace_id: workspaceId },
  }) as Promise<SlashCommand[]>;
}

export function listSessions(workspaceId: number): Promise<Session[]> {
  return invoke("rpc", {
    method: "session.list",
    params: { workspace_id: workspaceId },
  }) as Promise<Session[]>;
}

/** List the models/efforts an agent supports, plus its defaults. */
export function agentOptions(agent: string): Promise<AgentOptions> {
  return invoke("rpc", {
    method: "agent.options",
    params: { agent },
  }) as Promise<AgentOptions>;
}

/**
 * Start a session. `model`/`effort` are only appended to the params when the
 * caller passes them (`!== undefined`): omitting them lets the daemon apply the
 * agent's defaults, while an explicit `null` (the "Default" picker choice) is
 * forwarded as JSON null, which the daemon's `optional_field_str` reads as None.
 */
export function startSession(
  workspaceId: number,
  agent: string,
  model?: string | null,
  effort?: string | null,
): Promise<Session> {
  const params: {
    workspace_id: number;
    agent: string;
    model?: string | null;
    effort?: string | null;
  } = { workspace_id: workspaceId, agent };
  if (model !== undefined) params.model = model;
  if (effort !== undefined) params.effort = effort;
  return invoke("rpc", {
    method: "session.start",
    params,
  }) as Promise<Session>;
}

/**
 * Switch a running session's model/effort. `null` selects the agent default.
 * The daemon applies the change on the next turn and confirms via a switch-note
 * event; callers optimistically update the store in the meantime.
 */
export function setSessionModel(
  sessionId: number,
  model: string | null,
  effort: string | null,
): Promise<void> {
  return invoke("rpc", {
    method: "session.set_model",
    params: { session_id: sessionId, model, effort },
  }) as Promise<void>;
}

/**
 * Resize a PTY session's terminal to match the frontend xterm viewport, so
 * full-screen TUIs render at the right width. No-op server-side for structured
 * or idle sessions.
 */
export function resizeSession(
  sessionId: number,
  cols: number,
  rows: number,
): Promise<void> {
  return invoke("rpc", {
    method: "session.resize",
    params: { session_id: sessionId, cols, rows },
  }) as Promise<void>;
}

/**
 * Close a session tab: kills its process (if live) and permanently deletes the
 * session with its transcript and usage from the daemon.
 */
export function deleteSession(sessionId: number): Promise<void> {
  return invoke("rpc", {
    method: "session.delete",
    params: { session_id: sessionId },
  }) as Promise<void>;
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
