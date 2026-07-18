# Helm — Design Document

**Date:** 2026-07-18
**Status:** Approved (pending competitor-research appendix)

## What is Helm

Helm is a desktop agentic IDE orchestrator: a native app for running, monitoring, and reviewing many AI coding agents (Claude Code, Codex, Gemini CLI, any CLI) in parallel across isolated git worktrees. It competes with Superset, Conductor, and Emdash.

**Positioning (phased wedge):**
1. **Speed and native feel** — Tauri/Rust where competitors are Electron: instant startup, low memory, smooth with 20+ live sessions.
2. **True multi-CLI parity** — agents are first-class citizens behind one adapter interface, not Claude-first with bolt-ons.
3. **Batteries-included utils** — diff review, terminals, cost tracking, checkpoints, notifications in one tool.
4. **Persistent engine** — a daemon owns sessions, so agents keep running when the app is closed. Launch headline: "close Helm, your agents keep working."

**Product decisions:**
- Real product for others; closed source; free beta, pricing later.
- macOS first; Linux next; Windows last.
- Distribution: signed/notarized DMG + auto-updater (Tauri updater).

## Architecture

```
┌─────────────────────────────────────────────────┐
│  Helm.app (Tauri 2)                             │
│  ┌───────────────────┐  ┌────────────────────┐  │
│  │ React UI          │  │ Rust shell (thin)  │  │
│  │ Vite + TS         │◄─┤ - window mgmt      │  │
│  │ xterm.js panes    │  │ - daemon client    │  │
│  └───────────────────┘  │ - autostart helmd  │  │
│                         └─────────┬──────────┘  │
└───────────────────────────────────┼─────────────┘
                                    │ Unix socket (JSON-RPC)
                          ┌─────────▼──────────┐
                          │ helmd (Rust daemon)│
                          │ - session manager  │──► PTYs (portable-pty)
                          │ - agent adapters   │──► claude stream-json,
                          │ - worktree manager │    codex app-server, any CLI
                          │ - event bus        │──► git2 / gh
                          │ - SQLite store     │
                          │ - usage/cost meter │
                          └────────────────────┘
```

**Daemon from day one.** `helmd` owns PTYs, sessions, worktrees, and state. The Tauri app is a client over a local Unix socket. Sessions survive app quit/crash; future CLI, TUI, web, or mobile clients speak the same protocol.

**Rust workspace crates:**
- `helm-core` — domain logic: session state machine, agent adapters, worktree manager, event bus, store. No I/O framework assumptions.
- `helm-protocol` — the client↔daemon API contract (request/response + event subscription types).
- `helmd` — daemon binary: Unix-socket JSON-RPC server wrapping `helm-core`.
- `helm-tauri` — app shell: window management, daemon lifecycle (spawn if absent, version handshake, drain-before-restart on updates), thin command proxy.

**Frontend:** Vite + React + TypeScript. Zustand for state (a projection of daemon state — daemon is always source of truth), xterm.js for terminal panes, virtualized transcript and diff views. Next.js was considered and rejected: Tauri ships static bundles, so Next.js would run in export mode and add build complexity for no usable features.

**Agent integration (hybrid):** an `AgentAdapter` trait in `helm-core` — `spawn / send / interrupt / events()` — with two implementation families:
- **Structured** (rich UI): Claude Code via `--output-format stream-json --input-format stream-json` (+ resume tokens), Codex via `codex app-server` JSON-RPC / `codex exec` JSON.
- **Pty** (universal fallback): any CLI in a real pseudo-terminal, rendered with xterm.js.

Adapters normalize output into one `SessionEvent` enum: `Message`, `ToolCall`, `Diff`, `PermissionRequest`, `Cost`, `Status`. The UI renders events; it never knows which agent produced them.

**v1 first-class agents:** Claude Code + Codex (structured). Gemini CLI and everything else via PTY until phase 2. Custom agents definable in config (command, args template, adapter mode).

## UX

**1. Workspace view (primary surface)** — session-centric IDE layout:
- Left sidebar: projects → workspaces. Each workspace = one git worktree + branch, with live diff stat, agent status dot (running / waiting / needs review / idle), PR state.
- Center: session tabs. Transcript rendered from `SessionEvent`s — collapsible tool-call cards, agent text, inline actionable permission cards, cost/duration ticks. PTY agents get an xterm.js pane in the same slot. Composer with per-message agent picker and message queueing. Every workspace has a plain terminal tab in the worktree cwd.
- Right panel: Files / Changes / Review tabs. Changes = live diff vs base branch, virtualized, per-hunk stage/revert. Review = hunk comments that convert into an agent prompt.

**2. Board view (overview)** — all active sessions across projects as cards in status columns (Running / Waiting on input / Needs review / Done), click-through to workspace. The "monitor 12 agents at once" screen.

**3. Utils layer:**
- **Cost HUD** — per-session and daily token/cost meters from structured usage events; status bar + dashboard.
- **Notifications** — native macOS notifications on state transitions (finished, needs permission, errored), deep-link to session.
- **Checkpoints** — automatic git snapshot ref before each agent turn, one-click restore; agent-agnostic.

**New-workspace flow:** one keystroke → name → branch from base → worktree created → session starts with initial prompt.

## Data model (SQLite, owned by helmd)

- `projects` (repo path, base branch, settings)
- `workspaces` (project, worktree path, branch, base, status)
- `sessions` (workspace, agent type, adapter mode, state, resume token)
- `events` (session, seq, append-only SessionEvent log; PTY scrollback as chunked blobs)
- `checkpoints` (workspace, git ref, trigger, timestamp)
- `usage` (session, model, tokens in/out/cache, cost)

Config in `~/.helm/config.toml` (agent definitions, auto-allow rules). Secrets are never handled by Helm in v1 — each CLI keeps its own auth.

## Critical flows

- **Crash safety:** daemon persists events before forwarding to UI. On daemon crash + relaunch, structured sessions reattach via resume tokens (`claude --resume`, Codex thread resume). PTY sessions can't resume mid-process: marked "interrupted," scrollback intact, one-click restart.
- **Reconnect:** socket disconnects auto-reconnect; UI catches up with "events since seq N."
- **Worktree lifecycle:** create → work → merge/PR → archive prompts cleanup. Daemon refuses to delete a worktree with uncommitted changes; surfaces them instead.
- **Permissions:** structured adapters surface permission prompts as first-class events → UI cards + notification. Per-project auto-allow rules (allowlist patterns).
- **App/daemon updates:** version handshake on connect; mismatch triggers daemon restart only after draining (no sessions mid-task) or with user confirmation.

## Error handling

The daemon never dies from an agent failure — each session is an isolated task. Adapter errors mark the session `errored` with raw stderr attached. UI shows errored sessions in board + sidebar; restart preserves transcript.

## Testing

- `helm-core`: unit tests with mocked adapters and temp git repos — session state machine, event bus, worktree manager. Bulk of coverage.
- Adapters: replay integration tests against recorded real CLI transcripts (stream-json / app-server fixtures).
- `helm-protocol`: round-trip serialization tests.
- UI: Playwright E2E against a stub daemon for the core loop; unit tests for pure hooks/utils only.

## Phases

- **Phase 1 (MVP, dogfood daily):** core loop — projects, worktree workspaces, Claude Code + Codex structured sessions, PTY fallback, diff review panel, commit/PR — **plus** board view, cost HUD, notifications, checkpoints. macOS only.
- **Phase 2:** Gemini CLI structured adapter, MCP manager, review-comments-to-prompt polish, Linux.
- **Phase 3:** remote/mobile client on the daemon protocol, team features, Windows, pricing.

## Competitor analysis

*(Appendix pending — two research agents are compiling reports on Superset, Emdash, Conductor, Crystal, Vibe Kanban, Claude Squad, Sculptor, et al. Findings will be appended here.)*
