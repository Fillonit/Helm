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

interface SessionsStore {
  buffers: Record<number, SessionBuffer>;
  sessions: Record<number, Session>;
  ingest: (env: EventEnvelope) => void;
  hydrate: (sessionId: number) => Promise<void>;
  applyStatus: (sessionId: number, state: SessionState) => void;
  setSessions: (sessions: Session[]) => void;
}

export const useSessions = create<SessionsStore>((set, get) => ({
  buffers: {},
  sessions: {},
  ingest: (env): void => {
    const current = get().buffers[env.session_id] ?? emptyBuffer();
    const next = ingestEnvelope(current, env);
    set((prev) => ({
      buffers: { ...prev.buffers, [env.session_id]: next },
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
      for (const s of list) sessions[s.id] = s;
      return { sessions };
    });
  },
}));
