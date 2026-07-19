export type SessionState =
  | "starting"
  | "running"
  | "waiting_for_input"
  | "needs_review"
  | "errored"
  | "interrupted"
  | "done";

export interface Project {
  id: number;
  name: string;
  repo_path: string;
  base_branch: string;
  setup_script: string | null;
}

export interface Workspace {
  id: number;
  project_id: number;
  name: string;
  branch: string;
  worktree_path: string;
  base_branch: string;
  status: "active" | "archived";
}

export interface Session {
  id: number;
  workspace_id: number;
  agent: string;
  adapter: "structured" | "pty";
  state: SessionState;
  resume_token: string | null;
  model: string | null;
  effort: string | null;
}

export interface AgentOptions {
  models: string[];
  efforts: string[];
  default_model: string | null;
  default_effort: string | null;
}

export type SessionEvent =
  | { type: "message"; role: string; text: string }
  | { type: "tool_call"; id: string; name: string; input: unknown }
  | { type: "tool_result"; id: string; output: string; is_error: boolean }
  | {
      type: "cost";
      model: string;
      input_tokens: number;
      output_tokens: number;
      cost_usd: number;
    }
  | { type: "status"; state: SessionState }
  | { type: "pty_output"; data_base64: string }
  | { type: "permission_request"; request_id: string; description: string };

export interface EventEnvelope {
  session_id: number;
  seq: number;
  event: SessionEvent;
}

export interface DiffStat {
  additions: number;
  deletions: number;
}

export type FileChangeKind =
  "modified" | "added" | "deleted" | "renamed" | "untracked";

export interface FileChange {
  path: string;
  additions: number;
  deletions: number;
  kind: FileChangeKind;
}

export interface SlashCommand {
  name: string;
  kind: "command" | "skill" | "builtin";
  description: string | null;
}

export interface CreateProjectInput {
  name: string;
  repo_path: string;
  base_branch: string;
  setup_script?: string;
}
