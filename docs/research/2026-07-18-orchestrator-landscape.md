# Agentic Coding Orchestrators — Landscape Report (research, 2026-07-18)

Tools that run multiple AI coding CLI agents (Claude Code, Codex, Gemini CLI, etc.) in parallel, typically with git-worktree isolation and a review UI. (Superset + Emdash covered in the companion report.)

**Big status caveat up front:** this category is churning hard. As of mid-2026, three notable players have died or pivoted — **Terragon** shut down (Feb 2026), **Vibe Kanban**'s parent Bloop shut down (Apr 2026, now community-OSS), **Crystal** was renamed/superseded by Nimbalyst (Feb 2026), and **Omnara** archived its OSS repo and went closed-source. The recurring cause: no monetization on a mostly-free, BYO-subscription user base.

---

## Desktop / local GUI orchestrators

### Conductor (conductor.build) — the funded leader
- **Stack/platform:** macOS + Apple Silicon ONLY (no Intel/Win/Linux). Native-feeling Mac app; Electron vs native unconfirmed. Git worktrees for isolation.
- **Source:** Closed. (Note: `conductor-oss/conductor-mcp` on GitHub is a *different* product — Orkes/Netflix workflow engine.)
- **Agents:** Claude Code, Codex, Cursor, OpenCode.
- **Features:** Per-task workspace = own branch/worktree/terminal/diff/review path; parallel sessions; diff viewer; embedded terminal; "Checks" tab (git status, CI, deploys, comments, todos before merge); PR create + merge (⌘⇧P); Linear integration. MCP/notifications/mobile NOT confirmed in docs.
- **UX:** Workspace sidebar; each workspace is one shippable unit. Reviewers describe the mental shift to "coordinate 4 tasks + review" (tech-lead-over-juniors).
- **Business:** App free (BYO Claude login). YC S24, **$22M Series A** (Spark, Matrix). Melty Labs, ~6 ppl.
- **Strengths:** Most polished experience; responsive team (shipped fine-grained GitHub perms days after HN criticism). **Weaknesses:** must reinstall deps per worktree before testing; Mac-only; initial GitHub scope was "keys to the kingdom."
- Sources: conductor.build/docs · news.ycombinator.com/item?id=44594584 · thenewstack.io/a-hands-on-review-of-conductor-an-ai-parallel-runner-app/

### Sculptor (imbue.com) — container isolation + Pairing Mode
- **Stack:** Python + TS, Electron desktop, Docker container backend. Mac (Apple Silicon) + Linux; Intel/Win coming.
- **Source:** MIT, source-available research preview (~199 stars).
- **Agents:** Claude Code (primary), Codex (Dec 2025), Imbue's Pi; GPT-5 on roadmap.
- **Features:** **Per-agent Docker container** (not worktrees) — pitched explicitly against worktrees "sharing your env + reinstalling deps." Signature **Pairing Mode**: syncs an agent's containerized work into your local repo + git state in real time (solves the "can't preview my worktree" problem). Session persistence; built-in terminal; PR creation; workflow skills (fix-bug repro interview); merge-conflict detection; Suggestions code review. MCP planned.
- **Business:** Free beta; needs Anthropic API or Pro/Max. Free-personal + paid/enterprise later.
- **Strengths:** Safe "let Claude go rogue in a container" isolation; Pairing Mode praised as game-changer. **Weaknesses:** Linux crashes (Wayland/NVIDIA), container-runtime detection issues, parallel-DB-conflict concerns, Claude-first early on.
- Sources: imbue.com/sculptor · github.com/imbue-ai/sculptor · news.ycombinator.com/item?id=45427697

### Crystal (github.com/stravu/crystal) — DEPRECATED → Nimbalyst
- **Stack:** TypeScript ~97%, Electron. Cross-platform. Git worktrees. MIT, ~3.1k stars. Deprecated Feb 2026; succeeded by **Nimbalyst**.
- **Agents:** Claude Code + Codex only.
- **Features:** Parallel isolated sessions; run same prompt across sessions to compare; diff/review. Deliberately minimal. Cross-platform fork "Pane" markets itself as the maintained successor.
- Sources: github.com/stravu/crystal · nimbalyst.com/crystal/

---

## Web / kanban orchestrators

### Vibe Kanban (vibekanban.com) — SUNSETTING, broadest agent support
- **Stack:** Rust backend + TS frontend, `npx vibe-kanban` local web app. Apache-2.0, **~27.4k stars**. Bloop AI (YC). Shutting down Apr 10 2026 (no viable business model); transitioning to community-maintained.
- **Agents:** **10+** — Claude Code, Codex, Gemini CLI, Copilot, Amp, Cursor, OpenCode, Droid, CCR, Qwen.
- **Features:** Kanban planning; workspaces (branch + terminal + dev server each); diff review with **inline comments fed back to the agent**; live preview browser w/ devtools + click-to-edit; PR create/merge w/ AI descriptions; MCP (can act as an MCP server itself); remote access.
- **Weaknesses:** file-level isolation doesn't solve *logical* merge conflicts; slowdowns past ~4 concurrent tasks; kanban ceremony friction; ran agents with `--dangerously-skip-permissions` by default + collected analytics without clear consent early (HN backlash).
- Sources: github.com/BloopAI/vibe-kanban · vibekanban.com/blog/shutdown · news.ycombinator.com/item?id=44533004

### Cline Kanban (github.com/cline/kanban) — the live OSS kanban option
- Free OSS local web app via `cline --kanban`. Card = own terminal + ephemeral worktree; agent TUI + full worktree diff per card. Claude Code, Codex, Cline CLI (mixed fleet). Auto-commit + **dependency chains** between cards for long autonomous runs. The maintained heir to Vibe Kanban.
- Sources: github.com/cline/kanban · docs.cline.bot/usage/kanban

### Agent Kanban (agent-kanban.dev) — OSS board where a leader agent assigns workers who ship PRs. Claude Code, Codex, Gemini CLI, Copilot, Hermes.

---

## Terminal (TUI) orchestrators

### Claude Squad (github.com/smtg-ai/claude-squad) — de-facto TUI standard
- Go single binary composing **tmux** + **git worktrees** + **gh**. AGPL-3.0, **~8.1k stars**, active. No Windows (tmux dep).
- **Agents:** Claude Code, Codex, Gemini, Aider, OpenCode, Amp; any agent via `-p`.
- **Features:** Parallel sessions in one TUI; per-task worktree; background/"yolo" auto-accept; diff + preview tabs. **No MCP.**
- **Weaknesses:** hard tmux+worktree deps; sessions don't reliably survive restarts; worktrees need dep-reinstall per session.
- Sources: github.com/smtg-ai/claude-squad

### CCManager (github.com/kbwo/ccmanager) — broadest TUI agent support
- TypeScript TUI, MIT, ~1.2k stars. **8 CLIs**: Claude Code, Gemini, Codex, Cursor Agent, Copilot, Cline, OpenCode, Kimi. Real-time busy/waiting/idle detection; worktree lifecycle; copies Claude session context into new worktrees; hooks for env setup; devcontainer support; AI-verified Auto-Approve. No diff GUI / PR automation / remote.
- Sources: github.com/kbwo/ccmanager

### Uzi (github.com/devflowinc/uzi) — Go CLI, worktrees + tmux for many parallel agents, isolated dev servers w/ auto port mgmt, one-command merge. Also seen: `raine/workmux`, `agent-deck`.

---

## Remote / mobile control planes

### Omnara (omnara.com) — cross-device supervision
- OSS repo (Apache, ~2.7k stars) **archived Feb 2026**; pivoted to closed rewrite on the **Claude Agent SDK**, shipped as a Bun binary. YC S25.
- **Clients:** desktop (Mac/Win), web, iOS, Android, **Apple Watch**. Agents: Claude Code, Codex.
- **Features:** real-time cross-device monitoring; review/approve from phone; worktree isolation; **cloud sessions that persist when laptop goes offline** (laptop↔cloud switch with context + uncommitted code intact); voice control; auto PR; push/email/SMS notifications; MCP.
- Archived repo showed Free (10 agents/mo) + Pro $9/mo.
- Sources: github.com/omnara-ai/omnara · omnara.com · news.ycombinator.com/item?id=44878650

### Terragon / Terry (terragonlabs.com) — DEAD (shut down Feb 9 2026)
- Cloud background-agent orchestrator. Isolated sandbox container per agent; auto branch/commit/PR; **`terry` CLI** local takeover; MCP; automations; web + mobile + GitHub-comment control. Agents: Claude Code, Codex, Amp, Gemini. Snapshot `terragon-labs/terragon-oss` now Apache-2.0. Killed by lack of traction.
- Sources: github.com/terragon-labs/terragon-oss · news.ycombinator.com/item?id=45127766

### Cursor Cloud/Background Agents — closed, cloud VMs
- Isolated Ubuntu cloud VMs; controlled from Cursor Desktop, web, iOS, Slack, PR comments. "Computer Use" (Feb 2026) gives each agent a browser + video recording. Needs Pro ($20/mo); **Cloud Agents billed at model API pricing on top** (a PR can run $4-5). Ecosystem-locked.
- Sources: cursor.com/docs/background-agent

### Enterprise / cloud async agents (adjacent)
- **Factory Droid** (factory.ai): proprietary, $1.5B val; droids across desktop/CLI/SDK; enterprise features. Pro $20 / Plus $100 / Max $200.
- **Google Jules** (jules.google): Gemini async cloud agent → PR. Free 15 tasks/day; AI Pro $19.99 / Ultra $124.99.
- **Async** (async.build): autonomous cloud agent, ~66% SWE-Bench Verified.

### Single-agent tools often mentioned but NOT true orchestrators
- **Charm Crush**: Go TUI, FSL-1.1-MIT, ~26.6k stars — single-agent Claude-Code competitor, no worktree fleet.
- **Sourcegraph Amp**: subagents for intra-agent parallelism, not a worktree fleet.

---

## Synthesis

**Table-stakes:** worktree/container isolation; parallel sessions with status; diff review; Claude Code + Codex floor; free BYO-subscription (the category's financial curse).

**Differentiators among leaders:** solving the "worktree can't run" problem (Sculptor Pairing Mode, Cline per-card dev server); review UX depth (Vibe Kanban inline diff comments → agent); reach beyond desktop (Omnara/Cursor); polish + trust (Conductor); funding/durability.

**Recurring gaps / opportunities:**
1. **No monetization model** killed Terragon, Vibe Kanban; drove Omnara closed. A defensible business model is the open problem.
2. **Worktree friction** — dep reinstalls / no dev server per workspace is the #1 practical complaint.
3. **Logical merge conflicts unsolved** — nobody reconciles semantically-conflicting parallel changes.
4. **Review is the bottleneck, not execution** — tooling that makes review fast is underserved.
5. **Platform lock-in** — Mac-only leaders; cross-platform is a wedge.
6. **Security posture** — yolo defaults, broad scopes, silent analytics recur; least-privilege is a trust differentiator.
7. **Session durability** — sessions lost on restart are common; offline-surviving sessions are rare and valued.

**Bottom line:** feature parity on mechanics is basically reached. The unsolved layer: (a) a business model that survives BYO-subscription users, (b) making review the fast path, (c) semantic merge reconciliation.
