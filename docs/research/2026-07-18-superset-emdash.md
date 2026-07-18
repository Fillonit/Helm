# Superset vs Emdash — Agentic Coding Orchestrators (research, 2026-07-18)

Both are Electron desktop apps in the same category: orchestrate many CLI coding agents in parallel, each isolated in its own git worktree. Direct competitors. **Superset** = source-available (Elastic License 2.0), macOS-only, paid Pro tier, polished terminal-daemon architecture. **Emdash** = fully open-source (Apache 2.0), cross-platform, free, YC W26, more provider breadth.

---

## SUPERSET (superset.sh)

**1. What / stack / licensing / pricing**
- Electron desktop app, "The Code Editor for the AI Agents Era" — orchestrate 10+ ("100+" in marketing) CLI agents in parallel, each in its own git worktree/branch/terminal/env. By superset-sh.
- **Stack:** Electron + React + TypeScript + TailwindCSS v4; Bun runtime/pkg mgr, Turborepo, Vite, Biome, Drizzle ORM, Neon (Postgres), tRPC. Monorepo.
- **Open source?** Source-available, **Elastic License 2.0** — not true OSS. ~12.5k stars, ~1.1k forks.
- **Pricing:** Free = local workspaces, GitHub integration, BYO API keys. **Pro $20/mo ($15/mo annual)** → remote workspaces, unlimited users, Linear. Enterprise mentioned.
- **Platform:** macOS only (Win/Linux untested). iOS "coming soon." Deps: Bun 1.0+, Git 2.20+, GitHub CLI, Caddy.

**2. Features**
- Agents: Claude Code, OpenAI Codex CLI, Cursor Agent, Gemini CLI, GitHub Copilot, Mistral Vibe, Droid, Amp, Mastra Code, OpenCode, Pi, Polygraph ("any CLI agent").
- Git worktree isolation per agent; tab-based **split terminals persisting across app restarts**; diff viewer (review + edit before commit); in-app browser with **per-workspace port detection/forwarding**; **Automations** (scheduled agent sessions); **Remote workspaces** (Pro, incl. mobile access); command palette; model + reasoning-effort picker; status indicators + notifications; MCP tooling; built-in chat; one-click open-in-IDE (VS Code, Cursor, Xcode, JetBrains); own CLI.

**3. UX:** Workspaces contain parallel agent sessions; each shows changes, diff/PR review, branch. Command-palette navigation.

**4. CLI handling (its differentiator):** Wraps **PTYs**, not SDKs. Multi-process **persistent terminal daemon** keeps sessions alive across restarts, tracks ports, stores scrollback/cwd/mode. Agents = "terminal-agent rows" (command, args, prompt, prompt-transport mode, env). Main↔daemon RPC = **newline-delimited JSON over Unix domain sockets**; data stream decoupled from RPC so terminal floods don't block RPC (kernel-buffer backpressure). Scrollback `~/.superset/terminal-history/...`, 5MB cap, append-only.

**5. Weaknesses:** macOS-only; source-available not OSS; remote + Linear behind paywall; category-longevity skepticism.

---

## EMDASH (emdash.sh → emdash.ai, github.com/generalaction/emdash)

**1. What / stack / licensing / pricing**
- Electron "Open-Source Agentic Development Environment" — run agents in parallel, each in its own worktree; assign issues, monitor real-time status, compare/pit agents, review diffs, open PRs. **YC W26**, by generalaction.
- **Stack:** TypeScript (~99%), Electron, **pnpm**. Local-first, state in local **SQLite**, telemetry off by default.
- **Open source?** Yes — **Apache 2.0**. ~5.2k stars, ~540 forks, 145 releases, ~8.5k commits, **60K+ downloads**.
- **Pricing:** Free. Future monetization floated: bundled agent subscription + enterprise auth; orchestration layer stays OSS.
- **Platform:** **macOS (Apple Silicon + Intel), Windows (installer + portable), Linux (AppImage + .deb)** — cross-platform edge.

**2. Features**
- Auto-detects provider CLIs. **~22–25+ providers**: Claude Code, Codex, Gemini CLI, Cursor, OpenCode, Amp, Devin, Qwen Code, Droid, GitHub Copilot, Goose, Kiro (AWS), Pi, Hermes Agent, Antigravity, +more.
- Worktree isolation per task (branch/terminal/conversation/review separate); pre-cached worktrees → ~500–1000ms task startup; diff review → commit/push/**open PR/monitor CI**/merge; **broad issue trackers** (Linear, Jira, GitHub, Notion, Asana, GitLab, Featurebase, Monday.com, Forgejo, Plain); **MCP** (central sync across agents + MCP Registry); **remote SSH+SFTP** (cloud VM/GPU box, on-demand provisioning, keychain creds); in-app browser; built-in file editor; scheduled repeat work; prompt/skill/MCP hub; `$EMDASH_PORT` env var.
- Weaker/unmentioned: dedicated notifications, mobile app, explicit checkpoints/task-queue.

**3. UX:** Centralized dashboard — tasks (= isolated worktrees) launched from issues, monitored live, compared side by side; per-task tabs for conversation, diff, terminal, browser, files.

**4. CLI handling (deliberate):** Native CLIs wrapped in **embedded PTY terminals**, explicitly **NOT SDKs, NOT JSON parsing**. Quote: "We believe using the providers' native CLIs is the right approach. It gives you the full capabilities." Chosen for compatibility across 21+ providers.

**5. Weaknesses (Show HN #47140322, GH issues):** longevity skepticism (wrappers vs maturing CLIs; "Automaker" precedent); human-managing-many-agents doubts + cross-worktree state conflicts; bugs — Linux .deb NODE_MODULE_VERSION errors, remote-SSH provider detection failures, UI degrades at 78+ tasks; requested-missing: GitLab issues, web localhost mode, Windows code-signing, e2e testing, remote/mobile control.

---

## Head-to-head

| | Superset | Emdash |
|---|---|---|
| License | Source-available (ELv2) | **Open source (Apache 2.0)** |
| Platforms | macOS only | **mac/Win/Linux** |
| Price | Free + **$20/mo Pro** | **Free** |
| Providers | ~12 | **~22–25+** |
| CLI handling | PTY + persistent daemon | PTY (native CLIs, no SDK/JSON) |
| Standout | Persistent terminal daemon, port forwarding, automations | Provider + issue-tracker breadth, SSH, cross-platform, truly OSS |
| Backing | superset-sh | **YC W26 (generalaction)** |

Both wrap PTYs around native CLIs — neither uses the Claude Agent SDK or parses stream-json for the agent loop. Shared bet: max CLI compatibility over structured integration.

**Sources:** superset.sh; github.com/superset-sh/superset; superset.sh/blog/terminal-daemon-deep-dive; deepwiki.com/superset-sh/superset; docs.superset.sh; emdash.ai; github.com/generalaction/emdash; news.ycombinator.com/item?id=47140322.
