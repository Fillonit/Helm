import { useEffect, useMemo, useState } from "react";
import { PanelRight } from "lucide-react";
import { Button } from "./ui/Button";
import { StatusDot } from "./ui/StatusDot";
import { SessionTabs } from "./SessionTabs";
import { Transcript } from "./Transcript";
import { Composer } from "./Composer";
import { TerminalPane } from "./TerminalPane";
import { useSessions } from "../stores/sessions";
import { useWorkspaces } from "../stores/workspaces";
import { interruptSession, sendToSession, startSession } from "../lib/client";
import type { Session, Workspace } from "../lib/protocol";

const AGENTS = ["claude", "codex"] as const;

function workspaceSessions(
  sessions: Record<number, Session>,
  workspaceId: number,
): Session[] {
  return Object.values(sessions)
    .filter((s) => s.workspace_id === workspaceId)
    .sort((a, b) => a.id - b.id);
}

function StartBlock({
  onStart,
}: {
  onStart: (agent: string) => Promise<void>;
}): JSX.Element {
  const [agent, setAgent] = useState<string>(AGENTS[0]);
  const [starting, setStarting] = useState(false);

  const start = async (): Promise<void> => {
    setStarting(true);
    try {
      await onStart(agent);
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
 * The main pane for a selected workspace: a header (name, branch, active-tab
 * status, Interrupt/Archive) over a tab strip of the workspace's concurrent
 * sessions and the body of whichever tab is active — Transcript + Composer for
 * structured agents, a TerminalPane for PTY shells. Inactive tabs keep
 * streaming into their store buffers; their tab dots update live. An empty
 * workspace shows the start block instead.
 */
export function WorkspaceView({
  workspace,
}: {
  workspace: Workspace;
}): JSX.Element {
  const sessions = useSessions((s) => s.sessions);
  const buffers = useSessions((s) => s.buffers);
  const activeByWorkspace = useSessions((s) => s.activeSessionByWorkspace);
  const archive = useWorkspaces((s) => s.archive);
  const changesPanelCollapsed = useWorkspaces((s) => s.changesPanelCollapsed);
  const toggleChangesPanel = useWorkspaces((s) => s.toggleChangesPanel);

  const wsSessions = useMemo(
    () => workspaceSessions(sessions, workspace.id),
    [sessions, workspace.id],
  );

  // Reconcile the active tab whenever the workspace's session set changes:
  // first-on-load, and next-remaining should the active session disappear.
  const idsKey = wsSessions.map((s) => s.id).join(",");
  useEffect(() => {
    const ids = idsKey ? idsKey.split(",").map(Number) : [];
    useSessions.getState().reconcileActive(workspace.id, ids);
  }, [workspace.id, idsKey]);

  const activeId = activeByWorkspace[workspace.id];
  const active = activeId !== undefined ? sessions[activeId] : undefined;
  const buffer = active ? buffers[active.id] : undefined;
  const state = active?.state;

  const startAgent = async (agent: string): Promise<void> => {
    const session = await startSession(workspace.id, agent);
    const store = useSessions.getState();
    store.setSessions([session]);
    store.activateSession(workspace.id, session.id);
  };

  // Load prior events when switching to a session whose buffer isn't populated
  // yet. Live events continue to arrive via the daemon push stream.
  const activeSessionId = active?.id;
  useEffect(() => {
    if (activeSessionId !== undefined) {
      void useSessions.getState().hydrate(activeSessionId);
    }
  }, [activeSessionId]);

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
          {active && state === "running" ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void interruptSession(active.id)}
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
          <button
            type="button"
            aria-label="Toggle changes panel"
            aria-pressed={!changesPanelCollapsed}
            title="Changes panel (⌘⇧C)"
            onClick={toggleChangesPanel}
            className={`grid size-7 place-items-center rounded-md transition-colors hover:bg-raised ${
              changesPanelCollapsed
                ? "text-ink-3 hover:text-ink-2"
                : "text-accent"
            }`}
          >
            <PanelRight size={15} strokeWidth={1.75} />
          </button>
        </div>
      </header>

      {wsSessions.length > 0 ? (
        <SessionTabs
          sessions={wsSessions}
          activeId={activeId}
          onSelect={(id) =>
            useSessions.getState().activateSession(workspace.id, id)
          }
          onStart={(agent) => void startAgent(agent)}
        />
      ) : null}

      {active && state ? (
        active.adapter === "pty" ? (
          <TerminalPane
            key={active.id}
            sessionId={active.id}
            events={buffer?.events ?? []}
          />
        ) : (
          <>
            <Transcript key={active.id} events={buffer?.events ?? []} />
            <Composer
              key={active.id}
              agent={active.agent}
              state={state}
              onSend={(text) => void sendToSession(active.id, text)}
              onInterrupt={() => void interruptSession(active.id)}
            />
          </>
        )
      ) : (
        <StartBlock onStart={startAgent} />
      )}
    </div>
  );
}
