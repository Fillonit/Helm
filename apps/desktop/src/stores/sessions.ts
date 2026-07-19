import { create } from "zustand";
import type { EventEnvelope, Session, SessionState } from "../lib/protocol";
import { sessionEvents } from "../lib/client";

export interface SessionBuffer {
  events: EventEnvelope[];
  lastSeq: number;
}

export function ingestEnvelope(
  buf: SessionBuffer,
  env: EventEnvelope,
): SessionBuffer {
  if (buf.events.some((e) => e.seq === env.seq)) return buf;
  const events = [...buf.events, env].sort((a, b) => a.seq - b.seq);
  return { events, lastSeq: events[events.length - 1].seq };
}

const emptyBuffer = (): SessionBuffer => ({ events: [], lastSeq: 0 });

/**
 * The state carried by the latest `status` event in a buffer, if any. The
 * buffer is the authoritative record of a session's lifecycle: a `status`
 * push can arrive (and be buffered) before the `session.start` RPC response
 * adds the session record, so `setSessions` reconciles a freshly-loaded
 * session's state from its buffer rather than trusting the possibly-stale
 * state the RPC returned.
 */
export function latestStatusState(
  buf: SessionBuffer | undefined,
): SessionState | undefined {
  if (!buf) return undefined;
  for (let i = buf.events.length - 1; i >= 0; i--) {
    const ev = buf.events[i].event;
    if (ev.type === "status") return ev.state;
  }
  return undefined;
}

/**
 * Action for the per-workspace active-tab reducer:
 * - `activate` picks an explicit session (manual tab click, or the newest tab
 *   just created).
 * - `reconcile` reconciles the active tab against the workspace's current
 *   sessions (given first→last): keeps the active one if still present,
 *   otherwise falls back to the first remaining, dropping the entry when empty.
 */
export type SelectionAction =
  | { type: "activate"; workspaceId: number; sessionId: number }
  | { type: "reconcile"; workspaceId: number; sessionIds: number[] };

/** Pure reducer over `activeSessionByWorkspace`. */
export function selectSession(
  active: Record<number, number>,
  action: SelectionAction,
): Record<number, number> {
  if (action.type === "activate") {
    return { ...active, [action.workspaceId]: action.sessionId };
  }
  const { workspaceId, sessionIds } = action;
  const current = active[workspaceId];
  if (current !== undefined && sessionIds.includes(current)) return active;
  const next = { ...active };
  if (sessionIds.length === 0) delete next[workspaceId];
  else next[workspaceId] = sessionIds[0];
  return next;
}

/**
 * Ids of tabs with unseen activity: an inactive session whose buffer has
 * advanced past the last seq the user saw. The active tab is never unread (its
 * events are considered seen as they stream). Pure over the passed-in maps.
 */
export function unreadTabs(
  sessionIds: number[],
  activeId: number | undefined,
  lastSeq: Record<number, number>,
  lastSeen: Record<number, number>,
): Set<number> {
  const unread = new Set<number>();
  for (const id of sessionIds) {
    if (id === activeId) continue;
    if ((lastSeq[id] ?? 0) > (lastSeen[id] ?? 0)) unread.add(id);
  }
  return unread;
}

const ATTENTION_ORDER: SessionState[] = [
  "errored",
  "waiting_for_input",
  "needs_review",
  "running",
];

/**
 * The most attention-worthy state across a workspace's sessions, for the
 * sidebar dot. Priority: errored > waiting_for_input > needs_review > running;
 * otherwise the newest session's state. States are given oldest-first, so the
 * fallback is the last entry. Returns "idle" when the workspace has no sessions.
 */
export function sidebarState(states: SessionState[]): string {
  for (const s of ATTENTION_ORDER) {
    if (states.includes(s)) return s;
  }
  return states.length > 0 ? states[states.length - 1] : "idle";
}

interface SessionsStore {
  buffers: Record<number, SessionBuffer>;
  sessions: Record<number, Session>;
  activeSessionByWorkspace: Record<number, number>;
  /** Highest seq the user has seen per session (for the tab unread dot). */
  lastSeen: Record<number, number>;
  ingest: (env: EventEnvelope) => void;
  hydrate: (sessionId: number) => Promise<void>;
  applyStatus: (sessionId: number, state: SessionState) => void;
  setSessions: (sessions: Session[]) => void;
  removeSession: (sessionId: number) => void;
  activateSession: (workspaceId: number, sessionId: number) => void;
  reconcileActive: (workspaceId: number, sessionIds: number[]) => void;
}

export const useSessions = create<SessionsStore>((set, get) => ({
  buffers: {},
  sessions: {},
  activeSessionByWorkspace: {},
  lastSeen: {},
  ingest: (env): void => {
    const current = get().buffers[env.session_id] ?? emptyBuffer();
    const next = ingestEnvelope(current, env);
    // Events for the active tab are seen as they arrive, so its unread dot
    // stays clear; inactive tabs accumulate unread until activated.
    const session = get().sessions[env.session_id];
    const active =
      session !== undefined &&
      get().activeSessionByWorkspace[session.workspace_id] === env.session_id;
    set((prev) => ({
      buffers: { ...prev.buffers, [env.session_id]: next },
      lastSeen: active
        ? { ...prev.lastSeen, [env.session_id]: next.lastSeq }
        : prev.lastSeen,
    }));
    if (env.event.type === "status") {
      get().applyStatus(env.session_id, env.event.state);
    }
  },
  hydrate: async (sessionId): Promise<void> => {
    const current = get().buffers[sessionId] ?? emptyBuffer();
    const missed = await sessionEvents(sessionId, current.lastSeq);
    for (const env of missed) get().ingest(env);
  },
  applyStatus: (sessionId, state): void => {
    const session = get().sessions[sessionId];
    if (!session) return;
    set((prev) => ({
      sessions: { ...prev.sessions, [sessionId]: { ...session, state } },
    }));
  },
  setSessions: (list): void => {
    set((prev) => {
      const sessions = { ...prev.sessions };
      for (const s of list) {
        // Prefer the state from the session's own event buffer: a status push
        // may have already arrived (and been dropped by applyStatus because the
        // record didn't exist yet). Without this, a just-started session freezes
        // at the RPC's stale "starting" and the composer stays disabled forever.
        const derived = latestStatusState(prev.buffers[s.id]);
        sessions[s.id] = derived ? { ...s, state: derived } : s;
      }
      return { sessions };
    });
  },
  removeSession: (sessionId): void => {
    // Drop the closed session from every map. The owning WorkspaceView's
    // reconcileActive effect fires when the id list changes and re-picks the
    // active tab, so no active pointer is left dangling here.
    set((prev) => {
      const sessions = { ...prev.sessions };
      delete sessions[sessionId];
      const buffers = { ...prev.buffers };
      delete buffers[sessionId];
      const lastSeen = { ...prev.lastSeen };
      delete lastSeen[sessionId];
      return { sessions, buffers, lastSeen };
    });
  },
  activateSession: (workspaceId, sessionId): void => {
    set((prev) => ({
      activeSessionByWorkspace: selectSession(prev.activeSessionByWorkspace, {
        type: "activate",
        workspaceId,
        sessionId,
      }),
      // Selecting a tab marks everything currently buffered as seen.
      lastSeen: {
        ...prev.lastSeen,
        [sessionId]: prev.buffers[sessionId]?.lastSeq ?? 0,
      },
    }));
  },
  reconcileActive: (workspaceId, sessionIds): void => {
    set((prev) => ({
      activeSessionByWorkspace: selectSession(prev.activeSessionByWorkspace, {
        type: "reconcile",
        workspaceId,
        sessionIds,
      }),
    }));
  },
}));
