# Helm

Fast agentic IDE orchestrator. Run many AI coding agents (Claude Code, Codex, any CLI)
in parallel, each isolated in its own git worktree — with a persistent Rust daemon,
event-sourced sessions, automatic checkpoints, and cost tracking.

**Status:** pre-alpha. Engine, PTY + structured sessions, and the desktop app core
(workspace sidebar, live transcript, terminal pane) work; diff review, board view,
and notifications are in progress.

## Desktop app

A native macOS app (Tauri 2 + React) drives the full loop: projects and worktree
workspaces in the sidebar, a live transcript of structured agent sessions (message,
tool, and cost cards), an embedded terminal, and a per-workspace changes panel.

```bash
cd apps/desktop && pnpm install && pnpm tauri dev
```

Requires the workspace's Rust toolchain. `helmd` is auto-spawned from your `PATH`
(or `$HELMD_BIN`), so the daemon comes up with the app.

Pick each agent's model and reasoning effort from the chat — change it anytime;
Codex applies it on the next turn, Claude restarts with `--resume` so context is
preserved. Defaults are curated per agent and overridable in `~/.helm/config.toml`
(`models`, `efforts`, `default_model`, `default_effort` on an `[[agents]]` entry).

![Helm desktop app — a Claude session transcript with tool cards and a cost tick, a terminal tab, and the changes panel](docs/assets/helm-v0.1.png)

## Architecture

- `helm-protocol` — shared types: domain models, session events, ndjson RPC envelopes
- `helm-core` — engine: SQLite store, event bus, worktree manager, checkpoints, PTY adapter
- `helmd` — daemon: Unix-socket ndjson RPC server owning all sessions
- `apps/desktop` — Tauri 2 desktop app: React frontend + a thin Rust shell (`helm-tauri`) that owns the daemon connection

## Quickstart

Start the daemon. It listens on a Unix socket at `~/.helm/helmd.sock` (override the
data directory with `HELM_DATA_DIR`):

```bash
cargo run -p helmd &
nc -U ~/.helm/helmd.sock
```

Then drive it over the socket — one JSON request per line, one JSON response per line.
The transcript below is real output from a `cat` session (see the config example
further down); responses are shown indented under each request:

```jsonc
{"id":1,"method":"project.create","params":{"name":"demo","repo_path":"/path/to/repo","base_branch":"main"}}
// {"id":1,"result":{"id":1,"name":"demo","repo_path":"/path/to/repo","base_branch":"main","setup_script":null}}

{"id":2,"method":"workspace.create","params":{"project_id":1,"name":"my-feature"}}
// {"id":2,"result":{"id":1,"project_id":1,"name":"my-feature","branch":"helm/my-feature","worktree_path":"~/.helm/worktrees/helm-my-feature","status":"active"}}

{"id":3,"method":"session.start","params":{"workspace_id":1,"agent":"cat"}}
// {"id":3,"result":{"id":1,"workspace_id":1,"agent":"cat","adapter":"pty","state":"starting","resume_token":null}}

{"id":4,"method":"session.send","params":{"session_id":1,"text":"hello from helm"}}
// {"id":4,"result":null}

{"id":5,"method":"session.events","params":{"session_id":1,"after_seq":0}}
// {"id":5,"result":[
//   {"seq":1,"session_id":1,"event":{"type":"status","state":"running"}},
//   {"seq":2,"session_id":1,"event":{"type":"pty_output","data_base64":"aGVsbG8gZnJvbSBoZWxtDQo="}},
//   {"seq":3,"session_id":1,"event":{"type":"pty_output","data_base64":"aGVsbG8gZnJvbSBoZWxtDQo="}}
// ]}

{"id":6,"method":"checkpoint.list","params":{"workspace_id":1}}
// {"id":6,"result":[{"id":1,"workspace_id":1,"sha":"357544d0e7d553195fa397a10d27eb1f1e8699af","reason":"before turn","created_at":"2026-07-18 02:31:53"}]}

{"id":7,"method":"session.interrupt","params":{"session_id":1}}
// {"id":7,"result":null}

{"id":8,"method":"usage.summary","params":{}}
// {"id":8,"result":{"input_tokens":0,"output_tokens":0,"cost_usd":0.0}}
```

`pty_output.data_base64` is the raw PTY byte stream, base64-encoded. Here
`aGVsbG8gZnJvbSBoZWxtDQo=` decodes to `hello from helm\r\n` — the terminal echoes the
line once and `cat` echoes it back a second time.

For live streaming instead of polling, use `events.subscribe` (optionally with a
`session_id` filter and `after_seq`): the daemon replies once, replays the backlog,
then pushes new events as they happen.

## Agents

Two agents are built in — `claude` and `codex` — so if the CLI is on your `PATH`,
`session.start` with `"agent":"claude"` just works. Define additional agents in
`~/.helm/config.toml`; a named entry overrides a built-in of the same name:

```toml
[[agents]]
name = "aider"
command = "aider"
args = ["--no-auto-commits"]
adapter = "pty"
```

`claude` and `codex` default to structured mode — Helm parses their JSON streams
into typed events (messages, tool calls/results, real token/cost usage) instead of
scraping a terminal. Set `adapter = "pty"` on any agent to fall back to a plain
terminal session.

`session.interrupt` behaves differently per adapter, reflecting what each backend
supports. In a **pty** session it writes ctrl-C to the terminal and the child
decides what to do (it may exit, ending the session Interrupted). For **claude**
structured sessions it kills the long-lived session process, so the session ends
Interrupted — stream-json mode has no turn-abort control, so restart the session to
keep going. For **codex** structured sessions it kills only the current turn's
child; the session stays alive, records a `turn interrupted` system message in the
transcript, and returns to WaitingForInput ready for the next turn.

The quickstart above used a throwaway `cat` agent for a dependency-free demo:

```toml
[[agents]]
name = "cat"
command = "cat"
args = []
adapter = "pty"
```

## Checkpoints

Every `session.send` snapshots the worktree first (the `"before turn"` checkpoint you
see in `checkpoint.list`) — one-click undo for anything an agent does. Restore any
snapshot with `checkpoint.restore` (`{"checkpoint_id":1}`).
