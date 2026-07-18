import { useEffect, useMemo, useState } from "react";
import { Button } from "./ui/Button";
import { StatusDot } from "./ui/StatusDot";
import { Transcript } from "./Transcript";
import { Composer } from "./Composer";
import { TerminalPane } from "./TerminalPane";
import { useSessions } from "../stores/sessions";
import { useWorkspaces } from "../stores/workspaces";
import { interruptSession, sendToSession, startSession } from "../lib/client";
import type { Session, Workspace } from "../lib/protocol";

const AGENTS = ["claude", "codex"] as const;

function latestSession(
  sessions: Record<number, Session>,
  workspaceId: number,
): Session | undefined {
  let latest: Session | undefined;
  for (const s of Object.values(sessions)) {
    if (s.workspace_id !== workspaceId) continue;
    if (!latest || s.id > latest.id) latest = s;
  }
  return latest;
}

function StartBlock({ workspace }: { workspace: Workspace }): JSX.Element {
  const [agent, setAgent] = useState<string>(AGENTS[0]);
  const [starting, setStarting] = useState(false);

  const start = async (): Promise<void> => {
    setStarting(true);
    try {
      const session = await startSession(workspace.id, agent);
      useSessions.getState().setSessions([session]);
    } finally {
      setStarting(false);
    }
  };

  return (
    <div className="flex h-full flex-col items-center justify-center gap-5 px-6">
      <div className="flex flex-col items-center gap-3">
        <span className="text-[11px] font-medium uppercase tracking-wide text-ink-3">
          Agent
        </span>
        <div
          role="radiogroup"
          aria-label="Agent"
          className="inline-flex rounded-md border border-line bg-surface p-0.5"
        >
          {AGENTS.map((name) => {
            const selected = name === agent;
            return (
              <button
                key={name}
                type="button"
                role="radio"
                aria-checked={selected}
                onClick={() => setAgent(name)}
                className={`h-7 rounded-[5px] px-3 font-mono text-[12px] transition-colors ${
                  selected
                    ? "bg-raised text-ink shadow-[inset_0_0_0_1px_var(--border)]"
                    : "text-ink-3 hover:text-ink-2"
                }`}
              >
                {name}
              </button>
            );
          })}
        </div>
      </div>
      <Button
        variant="primary"
        onClick={() => void start()}
        disabled={starting}
      >
        {starting ? "Starting…" : "Start session"}
      </Button>
    </div>
  );
}

/**
 * The main pane for a selected workspace: a header (name, branch, live status,
 * Interrupt/Archive actions) over either a start block (no session yet) or the
 * transcript + composer for the workspace's single session.
 */
export function WorkspaceView({
  workspace,
}: {
  workspace: Workspace;
}): JSX.Element {
  const sessions = useSessions((s) => s.sessions);
  const buffers = useSessions((s) => s.buffers);
  const archive = useWorkspaces((s) => s.archive);

  const session = useMemo(
    () => latestSession(sessions, workspace.id),
    [sessions, workspace.id],
  );
  const buffer = session ? buffers[session.id] : undefined;
  const state = session?.state;

  // Load prior events when opening a session whose buffer isn't populated yet
  // (e.g. selecting a workspace that already ran before this app launched).
  // Live events continue to arrive via the daemon push stream.
  const sessionId = session?.id;
  useEffect(() => {
    if (sessionId !== undefined) void useSessions.getState().hydrate(sessionId);
  }, [sessionId]);

  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="flex shrink-0 items-center gap-3 border-b border-line-subtle px-4 py-2.5">
        <h1 className="shrink-0 text-[15px] font-semibold text-ink">
          {workspace.name}
        </h1>
        <span className="min-w-0 truncate font-mono text-[12px] text-ink-3">
          {workspace.branch}
        </span>
        {state ? <StatusDot state={state} withLabel /> : null}
        <div className="ml-auto flex shrink-0 items-center gap-1">
          {session && state === "running" ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void interruptSession(session.id)}
            >
              Interrupt
            </Button>
          ) : null}
          <Button
            variant="ghost"
            size="sm"
            onClick={() => void archive(workspace.id)}
          >
            Archive
          </Button>
        </div>
      </header>

      {session && state ? (
        session.adapter === "pty" ? (
          <TerminalPane
            key={session.id}
            sessionId={session.id}
            events={buffer?.events ?? []}
          />
        ) : (
          <>
            <Transcript events={buffer?.events ?? []} />
            <Composer
              agent={session.agent}
              state={state}
              onSend={(text) => void sendToSession(session.id, text)}
              onInterrupt={() => void interruptSession(session.id)}
            />
          </>
        )
      ) : (
        <StartBlock workspace={workspace} />
      )}
    </div>
  );
}
