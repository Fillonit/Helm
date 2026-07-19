import { useEffect, useMemo, useState } from "react";
import { PanelRight } from "lucide-react";
import { Button } from "./ui/Button";
import { StatusDot, statusColor, statusLabel } from "./ui/StatusDot";
import { Dialog } from "./ui/Dialog";
import { SessionTabs } from "./SessionTabs";
import { Transcript } from "./Transcript";
import { Composer } from "./Composer";
import { TerminalPane } from "./TerminalPane";
import { ModelPicker, loadAgentOptions } from "./ModelPicker";
import { unreadTabs, useSessions } from "../stores/sessions";
import { useWorkspaces } from "../stores/workspaces";
import { useDaemon } from "../stores/daemon";
import {
  deleteSession,
  interruptSession,
  sendToSession,
  setSessionModel,
  startSession,
} from "../lib/client";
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
  onStart: (
    agent: string,
    model: string | null,
    effort: string | null,
  ) => Promise<void>;
}): JSX.Element {
  const [agent, setAgent] = useState<string>(AGENTS[0]);
  const [model, setModel] = useState<string | null>(null);
  const [effort, setEffort] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);

  // Seed the picker from the selected agent's defaults whenever the agent
  // changes, so it opens on sensible values rather than a bare "Default".
  useEffect(() => {
    let cancelled = false;
    void loadAgentOptions(agent)
      .then((opts) => {
        if (cancelled) return;
        setModel(opts.default_model);
        setEffort(opts.default_effort);
      })
      .catch(() => {
        // loadAgentOptions rethrows to evict its cache entry; swallow here so a
        // daemon hiccup doesn't surface as an unhandled rejection. Defaults stay
        // unseeded and re-seed on the next mount.
      });
    return () => {
      cancelled = true;
    };
  }, [agent]);

  const start = async (): Promise<void> => {
    setStarting(true);
    try {
      await onStart(agent, model, effort);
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
      <ModelPicker
        agent={agent}
        model={model}
        effort={effort}
        onChange={(nextModel, nextEffort) => {
          setModel(nextModel);
          setEffort(nextEffort);
        }}
        disabled={starting}
      />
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
  const lastSeen = useSessions((s) => s.lastSeen);
  const activeByWorkspace = useSessions((s) => s.activeSessionByWorkspace);
  const archive = useWorkspaces((s) => s.archive);
  const changesPanelCollapsed = useWorkspaces((s) => s.changesPanelCollapsed);
  const toggleChangesPanel = useWorkspaces((s) => s.toggleChangesPanel);
  const daemonDown = useDaemon((s) => s.status === "down");
  const [confirmingArchive, setConfirmingArchive] = useState(false);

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

  const unread = useMemo(() => {
    const lastSeq: Record<number, number> = {};
    for (const s of wsSessions) lastSeq[s.id] = buffers[s.id]?.lastSeq ?? 0;
    return unreadTabs(
      wsSessions.map((s) => s.id),
      activeId,
      lastSeq,
      lastSeen,
    );
  }, [wsSessions, activeId, buffers, lastSeen]);

  const startAgent = async (
    agent: string,
    model?: string | null,
    effort?: string | null,
  ): Promise<void> => {
    const session = await startSession(workspace.id, agent, model, effort);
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
      <header className="flex h-[52px] shrink-0 items-center gap-3 border-b border-line-subtle px-4">
        <div className="flex min-w-0 items-baseline gap-2.5">
          <h1 className="shrink-0 text-[15px] font-semibold tracking-[-0.01em] text-ink">
            {workspace.name}
          </h1>
          <span className="min-w-0 truncate rounded-[var(--r-sm)] border border-line-subtle bg-panel px-1.5 py-0.5 font-mono text-[11px] text-ink-3">
            {workspace.branch}
          </span>
        </div>
        {state ? (
          <span
            className="pill shrink-0"
            style={{
              color: statusColor(state),
              background: `color-mix(in srgb, ${statusColor(state)} 10%, transparent)`,
              border: `1px solid color-mix(in srgb, ${statusColor(state)} 22%, transparent)`,
            }}
          >
            <StatusDot state={state} decorative />
            {statusLabel(state)}
          </span>
        ) : null}
        {active && active.adapter !== "pty" ? (
          <ModelPicker
            agent={active.agent}
            model={active.model}
            effort={active.effort}
            onChange={(model, effort) => {
              void setSessionModel(active.id, model, effort);
              useSessions
                .getState()
                .setSessions([{ ...active, model, effort }]);
            }}
          />
        ) : null}
        <div className="ml-auto flex shrink-0 items-center gap-1">
          <button
            type="button"
            aria-label="Toggle changes panel"
            aria-pressed={!changesPanelCollapsed}
            title="Changes panel (⌘⇧C)"
            onClick={toggleChangesPanel}
            className={`grid size-7 place-items-center rounded-[var(--r)] border transition-colors ${
              changesPanelCollapsed
                ? "border-transparent text-ink-3 hover:bg-card hover:text-ink-2"
                : "border-[color-mix(in_srgb,var(--accent)_20%,transparent)] bg-[color-mix(in_srgb,var(--accent)_8%,transparent)] text-accent"
            }`}
          >
            <PanelRight size={15} strokeWidth={1.75} />
          </button>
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
            onClick={() => setConfirmingArchive(true)}
          >
            Archive
          </Button>
        </div>
      </header>

      {wsSessions.length > 0 ? (
        <SessionTabs
          sessions={wsSessions}
          activeId={activeId}
          unread={unread}
          onSelect={(id) =>
            useSessions.getState().activateSession(workspace.id, id)
          }
          onStart={(agent) => void startAgent(agent)}
          onClose={(id) => {
            void deleteSession(id);
            useSessions.getState().removeSession(id);
            // Reconcile the active tab synchronously so closing the ACTIVE tab
            // picks a new one in the same tick — waiting for the post-paint
            // reconcileActive effect would flash the StartBlock for one frame.
            const remaining = wsSessions
              .map((s) => s.id)
              .filter((sid) => sid !== id);
            useSessions.getState().reconcileActive(workspace.id, remaining);
          }}
        />
      ) : null}

      {/*
        Opaque, isolated content region keyed by the active session. WKWebView
        keeps a promoted backing layer for the transcript's scrolling/animated
        content; without an opaque ground of its own the previous tab's pixels
        ghost through on switch (view appears to "split"). `key` tears the whole
        subtree down per session so no stale layer survives, `bg-canvas` gives
        each mount an opaque ground, and `isolate` keeps its compositing local.
      */}
      <div
        key={active?.id ?? "empty"}
        className="relative flex min-h-0 flex-1 flex-col bg-canvas [isolation:isolate]"
      >
        {active && state ? (
          active.adapter === "pty" ? (
            <TerminalPane sessionId={active.id} events={buffer?.events ?? []} />
          ) : (
            <>
              <Transcript
                events={buffer?.events ?? []}
                state={state}
                workspaceId={workspace.id}
              />
              <Composer
                agent={active.agent}
                state={state}
                workspaceId={workspace.id}
                daemonDown={daemonDown}
                onSend={(text) => sendToSession(active.id, text)}
                onInterrupt={() => void interruptSession(active.id)}
              />
            </>
          )
        ) : (
          <StartBlock onStart={startAgent} />
        )}
      </div>

      {confirmingArchive ? (
        <Dialog
          title="Archive workspace"
          onClose={() => setConfirmingArchive(false)}
        >
          <p className="text-[13px] text-ink-2">
            Archive{" "}
            <span className="font-medium text-ink">{workspace.name}</span>? Its
            worktree is removed; the branch and its commits are kept.
          </p>
          <div className="mt-5 flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setConfirmingArchive(false)}>
              Cancel
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                setConfirmingArchive(false);
                void archive(workspace.id);
              }}
            >
              Archive
            </Button>
          </div>
        </Dialog>
      ) : null}
    </div>
  );
}
