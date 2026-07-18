# Helm — Design Document

**Date:** 2026-07-18
**Status:** Approved

## What is Helm

Helm is a desktop agentic IDE orchestrator: a native app for running, monitoring, and reviewing many AI coding agents (Claude Code, Codex, Gemini CLI, any CLI) in parallel across isolated git worktrees. It competes with Superset, Conductor, and Emdash.

**Positioning (phased wedge):**
1. **Speed and native feel** — Tauri/Rust where competitors are Electron: instant startup, low memory, smooth with 20+ live sessions.
2. **True multi-CLI parity with structured depth** — every shipped orchestrator (Superset, Emdash, Conductor) wraps PTYs only; none parses stream-json or uses agent SDKs. Helm's hybrid adapters give structured tool-call cards, inline permission prompts, per-hunk review, and real cost data that PTY-only competitors cannot render — while the PTY fallback keeps universal CLI compatibility.
3. **Batteries-included utils** — diff review, terminals, cost tracking (no major competitor has a cost HUD), checkpoints, notifications in one tool.
4. **Persistent engine** — `helmd` owns full orchestration state, not just terminal scrollback (Superset's daemon persists terminals; ours persists structured sessions, resume tokens, and events) and exposes a protocol future CLI/TUI/mobile clients speak.

**North star from competitor research:** review — not execution — is the bottleneck when running many agents. Every UX decision optimizes time-to-reviewed-and-merged, not number of parallel sessions.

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

**Worktree friction (the category's #1 complaint):** per-project **setup scripts** run automatically on workspace creation (install deps, copy `.env`, seed DB — like Superset/Conductor's setup hooks) and **pre-warmed worktrees** (Emdash-style: keep one worktree pre-created per project so new-workspace start is sub-second).

**Trust posture:** no yolo/skip-permissions defaults; auto-allow is explicit per-project opt-in. Telemetry opt-in only. Least-privilege GitHub scopes via `gh`.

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

- **Phase 1 (MVP, dogfood daily):** core loop — projects, worktree workspaces (setup scripts + pre-warm), Claude Code + Codex structured sessions, PTY fallback, diff review panel, commit/PR — **plus** board view, cost HUD, notifications, checkpoints. macOS only.
- **Phase 2:** Gemini CLI structured adapter, MCP manager, review-comments-to-prompt polish, in-app dev-server preview with port detection, Linux.
- **Phase 3:** remote/mobile client on the daemon protocol, team features, Windows, pricing.

## Competitor analysis (July 2026)

### Direct competitors

| | Superset | Emdash | Conductor | Sculptor |
|---|---|---|---|---|
| Stack | Electron + React | Electron + TS | macOS app (closed) | Electron + Python/TS |
| License | Source-available (ELv2) | Apache 2.0 | Closed | MIT preview |
| Platforms | macOS only | mac/Win/Linux | macOS (Apple Silicon only) | mac + Linux |
| Price | Free + $20/mo Pro | Free (YC W26) | Free (YC S24, $22M A) | Free beta |
| Agents | ~12 via PTY | ~22–25 via PTY | 4 (Claude, Codex, Cursor, OpenCode) | Claude-first + Codex |
| CLI handling | PTY + persistent terminal daemon | PTY, explicitly no SDK/JSON | PTY | Docker container per agent |
| Standout | Terminal daemon, port forwarding, automations, remote workspaces (Pro) | Provider + issue-tracker breadth, SSH remote, cross-platform | Polish, Checks tab (CI/deploys pre-merge), Linear | Container isolation + Pairing Mode (live sync to local repo) |

**Critical shared fact:** all of them wrap PTYs around native CLIs. None parses stream-json, uses the Claude Agent SDK, or renders structured tool calls/costs/permissions. Their UIs are terminals with chrome. Helm's structured adapters are the wedge.

Superset's terminal daemon (nd-JSON over Unix sockets, persistent scrollback, data stream decoupled from RPC for backpressure) validates helmd's architecture — and its 5MB append-only scrollback cap and stream/RPC decoupling are lessons to copy.

### Adjacent landscape

- **TUI orchestrators:** Claude Squad (Go+tmux+worktrees, ~8k stars, no Windows, sessions don't survive restarts), CCManager (8 CLIs, state detection). Lightweight but no review UX.
- **Kanban:** Vibe Kanban (27k stars, Rust backend — sunsetting Apr 2026, no business model), Cline Kanban (maintained heir: card = worktree + dependency chains between cards).
- **Remote/mobile:** Omnara (cross-device incl. Watch; went closed-source, rewrote on Claude Agent SDK), Terragon (dead Feb 2026), Cursor Cloud Agents (VM-based, expensive, ecosystem-locked).

### Category lessons

1. **The graveyard is real:** Terragon dead, Vibe Kanban sunsetting, Crystal deprecated, Omnara closed-sourced — all free BYO-subscription tools without a business model. Validates closed-source + planned pricing; survivors are funded (Conductor) or monetized (Superset Pro).
2. **Worktree friction is the #1 practical complaint** — dep reinstalls, no dev server per workspace. Addressed in v1 (setup scripts, pre-warm) and phase 2 (port-detecting preview). Sculptor's Pairing Mode (container work syncing into the local repo live) is the most-praised answer; worth studying for a later phase.
3. **Review is the bottleneck, not execution.** Parallelism is solved; reviewing N agents' output is not. Vibe Kanban's inline-diff-comments-to-agent set the bar. This is Helm's north star.
4. **Trust failures recur:** yolo-mode defaults, silent analytics, over-broad GitHub scopes each triggered backlash. Helm ships least-privilege defaults, opt-in telemetry.
5. **Unsolved open problem:** semantic/logical merge conflicts across parallel agents (file isolation doesn't prevent logically conflicting changes). Nobody has this; potential future differentiator.
6. **Scale limits observed elsewhere:** Emdash UI degrades at ~78 tasks; Vibe Kanban slows past ~4 concurrent. Helm's Rust daemon + virtualized UI should make "20 smooth sessions" a demoable benchmark.

*(Full research reports with sources: Superset/Emdash deep-dive and landscape survey, July 2026 — see docs/research/.)*
