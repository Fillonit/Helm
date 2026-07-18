# Helm Phase 4 — Desktop App Core Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The visible product: a Tauri 2 macOS app that connects to helmd, shows projects → worktree workspaces in a sidebar, renders structured agent sessions as a beautiful transcript (message/tool/cost cards) or an embedded terminal (PTY), and drives the full loop — new workspace → start agent → send → watch → interrupt.

**Architecture:** `apps/desktop` holds a Vite + React + TS frontend and a `src-tauri` Rust crate (`helm-tauri`, joins the cargo workspace). The Rust shell owns the daemon connection: it pings/spawns helmd, exposes one `rpc(method, params)` Tauri command, and forwards `events.subscribe` pushes as Tauri events (`helm://event`). The frontend never touches the socket — a thin TS client wraps `invoke`, Zustand stores project the daemon state, components render it. Diff panel, board view, notifications, and cost HUD are **Plan 5** — this plan ships the dogfoodable core.

**Tech Stack:** Tauri 2, Vite 6, React 18, TypeScript strict, Tailwind CSS v4 (`@theme` tokens), Zustand 5, lucide-react, @xterm/xterm + @xterm/addon-fit, @fontsource-variable/instrument-sans, @fontsource/ibm-plex-mono, vitest (stores/utils only). Package manager: pnpm.

## Design System (binding for every UI task)

Aesthetic: **precision instrument panel** — dark-first, near-black warm graphite, hairline borders instead of shadows, ONE accent (phosphor teal) used sparingly for focus/active/running, generous 4px-rhythm spacing at desktop density. No purple gradients, no glassmorphism, no emoji icons (Lucide only), no Inter.

CSS tokens (defined once in Task 3, consumed everywhere — components NEVER hardcode hex):
```css
--bg: #0A0B0D;            /* app background */
--surface: #121317;       /* panels, sidebar */
--surface-raised: #17181D;/* cards, popovers */
--border: #26272C;        /* hairline 1px borders */
--border-subtle: #1C1D22; /* intra-panel dividers */
--text: #E8E9EC;          /* primary text (13.9:1 on --bg) */
--text-secondary: #9DA0A8;/* secondary (6.7:1) */
--text-faint: #63666E;    /* metadata (3.2:1 — large/non-essential only) */
--accent: #2DD4BF;        /* phosphor teal: focus rings, active nav, primary buttons */
--accent-dim: #134E48;    /* accent washes/hover fills */
--accent-hover: #3BE0CB;  /* primary button hover */
--accent-active: #28BFAC; /* primary button pressed */
--accent-contrast: #06251F; /* text on accent fills */
--status-running: #2DD4BF;
--status-waiting: #F5B84B;/* amber — agent waiting on you */
--status-review: #A78BFA; /* soft violet — needs review */
--status-done: #4ADE80;
--status-error: #F87171;
--status-idle: #63666E;
```
- **Type:** UI = `Instrument Sans Variable` (self-hosted via @fontsource — Tauri must work offline, NO CDN imports); code/transcript = `IBM Plex Mono` 400/500. Scale: 11px labels/badges, 13px UI default, 12.5px mono transcript, 15px section headings, 20px view titles. `font-variant-numeric: tabular-nums` on all counters/costs/diff stats.
- **Shape:** radius 6px controls, 10px cards/panels; 1px `--border` hairlines; shadows only on popovers/dialogs (`0 8px 24px rgb(0 0 0 / 0.5)`).
- **Motion:** 150–250ms, `ease-out` enter / `ease-in` exit; transform/opacity only; new transcript cards fade+rise 8px with 30ms stagger; running status dots pulse (opacity 1→0.4, 2s); everything gated behind `@media (prefers-reduced-motion: reduce)`.
- **A11y:** visible 2px `--accent` focus rings on all interactives; icon-only buttons get `aria-label`; status never conveyed by color alone (dot + label text); min click target 24×24 with padding to 32px hit area (desktop pointer density).

## Global Constraints

- macOS only. Node ≥ 20, pnpm ≥ 9, Rust workspace conventions from Phases 1–3 (`cargo fmt`, `clippy --workspace -- -D warnings` clean; Conventional Commits, subject < 72 chars; plain `git commit`, NEVER `--author`).
- TypeScript `strict: true`; no `any` (use `unknown` + narrowing); explicit return types on exported functions. Prettier defaults; no `console.log` in committed code.
- All frontend state flows one way: Tauri event / rpc response → Zustand store → components. Components never call `invoke` directly — always through `src/lib/client.ts`.
- Rust side reuses `helm-protocol` types — never redeclare protocol shapes in Rust. TS mirrors them in ONE file (`src/lib/protocol.ts`).
- `pnpm test` (vitest) and `pnpm build` (tsc + vite build) must pass at the end of every task; `cargo clippy --workspace -- -D warnings` stays clean (helm-tauri joins the workspace).
- Design tokens above are law: any hex color outside `tokens.css` is a review defect.

---

### Task 1: Scaffold the Tauri 2 app

**Files:**
- Create: `apps/desktop/package.json`, `apps/desktop/vite.config.ts`, `apps/desktop/tsconfig.json`, `apps/desktop/index.html`, `apps/desktop/src/main.tsx`, `apps/desktop/src/App.tsx`, `apps/desktop/src-tauri/Cargo.toml`, `apps/desktop/src-tauri/tauri.conf.json`, `apps/desktop/src-tauri/src/main.rs`, `apps/desktop/src-tauri/src/lib.rs`, `apps/desktop/src-tauri/build.rs`, `apps/desktop/src-tauri/capabilities/default.json`, `apps/desktop/.gitignore`
- Modify: root `Cargo.toml` (workspace members), root `.gitignore`

**Interfaces:**
- Consumes: nothing.
- Produces: `pnpm tauri dev` opens a native window rendering the React app; crate `helm-tauri` builds inside the workspace. Later tasks rely on the exact paths above and the `helm_tauri_lib::run()` entry.

- [ ] **Step 1: Frontend scaffold**

`apps/desktop/package.json`:
```json
{
  "name": "helm-desktop",
  "private": true,
  "version": "0.1.0",
  "type": "module",
  "scripts": {
    "dev": "vite",
    "build": "tsc -b && vite build",
    "preview": "vite preview",
    "test": "vitest run",
    "tauri": "tauri"
  },
  "dependencies": {
    "@fontsource-variable/instrument-sans": "^5.1.0",
    "@fontsource/ibm-plex-mono": "^5.1.0",
    "@tauri-apps/api": "^2.1.0",
    "@xterm/addon-fit": "^0.10.0",
    "@xterm/xterm": "^5.5.0",
    "lucide-react": "^0.468.0",
    "react": "^18.3.1",
    "react-dom": "^18.3.1",
    "zustand": "^5.0.2"
  },
  "devDependencies": {
    "@tailwindcss/vite": "^4.0.0",
    "@tauri-apps/cli": "^2.1.0",
    "@types/react": "^18.3.12",
    "@types/react-dom": "^18.3.1",
    "@vitejs/plugin-react": "^4.3.4",
    "tailwindcss": "^4.0.0",
    "typescript": "^5.6.3",
    "vite": "^6.0.3",
    "vitest": "^2.1.8"
  }
}
```

`apps/desktop/vite.config.ts`:
```ts
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: { target: "safari15" },
});
```

`apps/desktop/tsconfig.json`:
```json
{
  "compilerOptions": {
    "target": "ES2022",
    "lib": ["ES2022", "DOM", "DOM.Iterable"],
    "module": "ESNext",
    "moduleResolution": "bundler",
    "jsx": "react-jsx",
    "strict": true,
    "noUnusedLocals": true,
    "noUnusedParameters": true,
    "noEmit": true,
    "skipLibCheck": true,
    "types": ["vite/client"]
  },
  "include": ["src"]
}
```

`apps/desktop/index.html`:
```html
<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>Helm</title>
  </head>
  <body>
    <div id="root"></div>
    <script type="module" src="/src/main.tsx"></script>
  </body>
</html>
```

`apps/desktop/src/main.tsx`:
```tsx
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
```

`apps/desktop/src/App.tsx`:
```tsx
export default function App(): JSX.Element {
  return <div style={{ padding: 24, color: "#E8E9EC", background: "#0A0B0D", minHeight: "100vh" }}>Helm</div>;
}
```

`apps/desktop/.gitignore`:
```
node_modules
dist
```

- [ ] **Step 2: Tauri shell crate**

`apps/desktop/src-tauri/Cargo.toml`:
```toml
[package]
name = "helm-tauri"
version.workspace = true
edition.workspace = true

[lib]
name = "helm_tauri_lib"
crate-type = ["staticlib", "cdylib", "rlib"]

[build-dependencies]
tauri-build = { version = "2", features = [] }

[dependencies]
helm-protocol = { path = "../../../crates/helm-protocol" }
tauri = { version = "2", features = [] }
tokio.workspace = true
serde.workspace = true
serde_json.workspace = true
anyhow.workspace = true
dirs.workspace = true
```

`apps/desktop/src-tauri/build.rs`:
```rust
fn main() {
    tauri_build::build()
}
```

`apps/desktop/src-tauri/src/main.rs`:
```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    helm_tauri_lib::run()
}
```

`apps/desktop/src-tauri/src/lib.rs`:
```rust
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running helm");
}
```

`apps/desktop/src-tauri/tauri.conf.json`:
```json
{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "Helm",
  "version": "0.1.0",
  "identifier": "tech.fillonit.helm",
  "build": {
    "beforeDevCommand": "pnpm dev",
    "devUrl": "http://localhost:1420",
    "beforeBuildCommand": "pnpm build",
    "frontendDist": "../dist"
  },
  "app": {
    "windows": [
      {
        "title": "Helm",
        "width": 1280,
        "height": 800,
        "minWidth": 960,
        "minHeight": 600,
        "titleBarStyle": "Overlay",
        "hiddenTitle": true
      }
    ],
    "security": { "csp": null }
  },
  "bundle": { "active": false }
}
```

`apps/desktop/src-tauri/capabilities/default.json`:
```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "default",
  "windows": ["main"],
  "permissions": ["core:default", "core:event:default"]
}
```

Add to root `Cargo.toml` members: `"apps/desktop/src-tauri"`. Add to root `.gitignore`:
```
apps/desktop/src-tauri/gen/
apps/desktop/src-tauri/target/
```
(the crate shares the workspace `target/`, already ignored — the `gen/` schemas dir is the new one).

- [ ] **Step 3: Install and verify**

Run: `cd apps/desktop && pnpm install && pnpm build`
Expected: tsc + vite build succeed.

Run: `cd /Users/fillonitibishi/Documents/Projects/Helm && cargo build -p helm-tauri`
Expected: compiles (tauri codegen needs the frontend `dist/` from the previous step).

Run (manual smoke, keep it brief): `cd apps/desktop && pnpm tauri dev` — a native window titled Helm opens showing the dark placeholder. Ctrl-C to stop.

- [ ] **Step 4: Commit**

```bash
git add -A
git commit -m "feat(app): scaffold tauri 2 desktop shell with vite react frontend"
```

---

### Task 2: Daemon bridge in helm-tauri

**Files:**
- Create: `apps/desktop/src-tauri/src/daemon.rs`
- Modify: `apps/desktop/src-tauri/src/lib.rs`

**Interfaces:**
- Consumes: helmd's ndjson socket protocol (`RpcRequest`/`RpcResponse`/`ServerMessage` from helm-protocol), socket at `$HELM_DATA_DIR|~/.helm/helmd.sock`.
- Produces (frontend contract):
  - Tauri command `rpc(method: String, params: Value) -> Result<Value, String>` — sends one request, returns `result` or maps daemon `error.message` / transport failure into `Err(String)`.
  - Tauri command `daemon_status() -> Result<String, String>` — returns the daemon version (connects + `version` call), used by the UI health banner.
  - On startup: connects to the socket (spawning `helmd` if the socket is absent/stale — binary from `$HELMD_BIN` if set, else `helmd` on PATH), calls `events.subscribe` (no filter), and emits every push as Tauri event **`helm://event`** with the `EventEnvelope` JSON as payload. On connection loss it retries every 2s and emits **`helm://daemon`** with payload `"down"` / `"up"` on transitions.
  - Request/response correlation: monotonically increasing `id`, pending map `id -> oneshot::Sender<RpcResponse>`; pushes (no `id`) route to the event emitter.

- [ ] **Step 1: Write the failing test**

`apps/desktop/src-tauri/src/daemon.rs` (tests at bottom — they exercise the connection layer against a stub ndjson server, no tauri types involved):
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    /// Stub daemon: answers ping/version, echoes params for "echo",
    /// and pushes one canned event after answering "events.subscribe".
    async fn stub_daemon(listener: UnixListener) {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                    let id = req["id"].as_u64().unwrap();
                    let resp = match req["method"].as_str().unwrap() {
                        "version" => serde_json::json!({"id": id, "result": {"version": "stub"}, "error": null}),
                        "echo" => serde_json::json!({"id": id, "result": req["params"], "error": null}),
                        "events.subscribe" => serde_json::json!({"id": id, "result": {"subscribed": true}, "error": null}),
                        _ => serde_json::json!({"id": id, "result": null, "error": {"code": -32601, "message": "unknown"}}),
                    };
                    write.write_all(format!("{resp}\n").as_bytes()).await.unwrap();
                    if req["method"] == "events.subscribe" {
                        let push = serde_json::json!({"event": {"session_id": 1, "seq": 1, "event": {"type": "status", "state": "running"}}});
                        write.write_all(format!("{push}\n").as_bytes()).await.unwrap();
                    }
                }
            });
        }
    }

    #[tokio::test]
    async fn rpc_round_trip_and_error_mapping() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("helmd.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(stub_daemon(listener));

        let (client, mut pushes) = DaemonClient::connect(&sock).await.unwrap();
        let v = client.call("version", serde_json::Value::Null).await.unwrap();
        assert_eq!(v["version"], "stub");
        let echoed = client.call("echo", serde_json::json!({"x": 1})).await.unwrap();
        assert_eq!(echoed["x"], 1);
        let err = client.call("nope", serde_json::Value::Null).await.unwrap_err();
        assert!(err.contains("unknown"));

        // subscribe: response resolves AND the push arrives on the push channel
        let sub = client.call("events.subscribe", serde_json::Value::Null).await.unwrap();
        assert_eq!(sub["subscribed"], true);
        let push = tokio::time::timeout(std::time::Duration::from_secs(5), pushes.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(push["session_id"], 1);
    }

    #[tokio::test]
    async fn concurrent_calls_correlate_by_id() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("helmd.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(stub_daemon(listener));
        let (client, _pushes) = DaemonClient::connect(&sock).await.unwrap();

        let (a, b) = tokio::join!(
            client.call("echo", serde_json::json!({"n": "a"})),
            client.call("echo", serde_json::json!({"n": "b"}))
        );
        assert_eq!(a.unwrap()["n"], "a");
        assert_eq!(b.unwrap()["n"], "b");
    }
}
```

Add `tempfile.workspace = true` to helm-tauri `[dev-dependencies]`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-tauri`
Expected: FAIL to compile — `DaemonClient` not defined.

- [ ] **Step 3: Implement the client + tauri wiring**

Top of `apps/desktop/src-tauri/src/daemon.rs`:
```rust
use helm_protocol::{RpcRequest, ServerMessage};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, Mutex};

/// ndjson RPC client for helmd. `call` resolves by id; server pushes
/// (EventPush lines without an id) arrive on the returned mpsc receiver.
#[derive(Clone)]
pub struct DaemonClient {
    next_id: Arc<AtomicU64>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>,
    writer: mpsc::UnboundedSender<String>,
}

impl DaemonClient {
    pub async fn connect(sock: &Path) -> Result<(Self, mpsc::UnboundedReceiver<Value>), String> {
        let stream = UnixStream::connect(sock)
            .await
            .map_err(|e| format!("cannot connect to helmd: {e}"))?;
        let (read_half, mut write_half) = stream.into_split();

        let (writer_tx, mut writer_rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = writer_rx.recv().await {
                if write_half.write_all(format!("{line}\n").as_bytes()).await.is_err() {
                    break;
                }
            }
        });

        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (push_tx, push_rx) = mpsc::unbounded_channel::<Value>();

        let pending_reader = pending.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(read_half).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                match serde_json::from_str::<ServerMessage>(&line) {
                    Ok(ServerMessage::Response(resp)) => {
                        if let Some(tx) = pending_reader.lock().await.remove(&resp.id) {
                            let outcome = match resp.error {
                                Some(err) => Err(err.message),
                                None => Ok(resp.result.unwrap_or(Value::Null)),
                            };
                            let _ = tx.send(outcome);
                        }
                    }
                    Ok(ServerMessage::Push(push)) => {
                        let _ = push_tx.send(serde_json::to_value(push.event).unwrap_or(Value::Null));
                    }
                    Err(_) => {} // tolerate garbage
                }
            }
            // connection closed: fail all pending calls
            for (_, tx) in pending_reader.lock().await.drain() {
                let _ = tx.send(Err("daemon connection lost".into()));
            }
        });

        Ok((
            DaemonClient { next_id: Arc::new(AtomicU64::new(1)), pending, writer: writer_tx },
            push_rx,
        ))
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let req = RpcRequest { id, method: method.into(), params };
        self.writer
            .send(serde_json::to_string(&req).map_err(|e| e.to_string())?)
            .map_err(|_| "daemon connection lost".to_string())?;
        rx.await.map_err(|_| "daemon connection lost".to_string())?
    }
}

pub fn socket_path() -> PathBuf {
    std::env::var("HELM_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs::home_dir().expect("no home directory").join(".helm"))
        .join("helmd.sock")
}

/// Spawn helmd if nothing answers on the socket. Uses $HELMD_BIN or `helmd` from PATH.
pub async fn ensure_daemon(sock: &Path) -> Result<(), String> {
    if UnixStream::connect(sock).await.is_ok() {
        return Ok(());
    }
    let bin = std::env::var("HELMD_BIN").unwrap_or_else(|_| "helmd".into());
    std::process::Command::new(&bin)
        .spawn()
        .map_err(|e| format!("cannot start helmd ({bin}): {e}"))?;
    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        if UnixStream::connect(sock).await.is_ok() {
            return Ok(());
        }
    }
    Err("helmd did not come up within 5s".into())
}
```

Rewrite `apps/desktop/src-tauri/src/lib.rs`:
```rust
mod daemon;

use daemon::DaemonClient;
use serde_json::Value;
use tauri::{Emitter, Manager};
use tokio::sync::RwLock;

struct AppState {
    client: RwLock<Option<DaemonClient>>,
}

#[tauri::command]
async fn rpc(state: tauri::State<'_, AppState>, method: String, params: Value) -> Result<Value, String> {
    let guard = state.client.read().await;
    let client = guard.as_ref().ok_or("daemon not connected")?;
    client.call(&method, params).await
}

#[tauri::command]
async fn daemon_status(state: tauri::State<'_, AppState>) -> Result<String, String> {
    let guard = state.client.read().await;
    let client = guard.as_ref().ok_or("daemon not connected")?;
    let v = client.call("version", Value::Null).await?;
    Ok(v["version"].as_str().unwrap_or("unknown").to_string())
}

async fn connect_loop(handle: tauri::AppHandle) {
    let sock = daemon::socket_path();
    loop {
        if daemon::ensure_daemon(&sock).await.is_ok() {
            if let Ok((client, mut pushes)) = DaemonClient::connect(&sock).await {
                let subscribed = client.call("events.subscribe", Value::Null).await.is_ok();
                if subscribed {
                    *handle.state::<AppState>().client.write().await = Some(client);
                    let _ = handle.emit("helm://daemon", "up");
                    while let Some(event) = pushes.recv().await {
                        let _ = handle.emit("helm://event", event);
                    }
                }
            }
        }
        *handle.state::<AppState>().client.write().await = None;
        let _ = handle.emit("helm://daemon", "down");
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

pub fn run() {
    tauri::Builder::default()
        .manage(AppState { client: RwLock::new(None) })
        .invoke_handler(tauri::generate_handler![rpc, daemon_status])
        .setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(connect_loop(handle));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running helm");
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-tauri && cargo clippy --workspace -- -D warnings`
Expected: 2 tests PASS, clippy clean.

- [ ] **Step 5: Commit**

```bash
git add apps/desktop/src-tauri/ Cargo.lock
git commit -m "feat(app): add daemon bridge with rpc command and event forwarding"
```

---

### Task 3: Design system foundation

**Files:**
- Create: `apps/desktop/src/styles/tokens.css`, `apps/desktop/src/components/ui/Button.tsx`, `apps/desktop/src/components/ui/StatusDot.tsx`, `apps/desktop/src/components/ui/Spinner.tsx`
- Modify: `apps/desktop/src/main.tsx`, `apps/desktop/src/App.tsx`

**Interfaces:**
- Consumes: fonts from @fontsource packages (already in package.json).
- Produces: the token sheet every later task imports; `Button` (`variant: "primary" | "ghost" | "danger"`, `size: "sm" | "md"`), `StatusDot` (`state: SessionStateLike`, pulsing when running, with visible label option), `Spinner`. Every component uses ONLY `var(--…)` tokens via Tailwind arbitrary values or plain CSS.

- [ ] **Step 1: Token sheet**

`apps/desktop/src/styles/tokens.css`:
```css
@import "tailwindcss";

:root {
  --bg: #0A0B0D;
  --surface: #121317;
  --surface-raised: #17181D;
  --border: #26272C;
  --border-subtle: #1C1D22;
  --text: #E8E9EC;
  --text-secondary: #9DA0A8;
  --text-faint: #63666E;
  --accent: #2DD4BF;
  --accent-dim: #134E48;
  --status-running: #2DD4BF;
  --status-waiting: #F5B84B;
  --status-review: #A78BFA;
  --status-done: #4ADE80;
  --status-error: #F87171;
  --status-idle: #63666E;
  --font-ui: "Instrument Sans Variable", ui-sans-serif, system-ui, sans-serif;
  --font-mono: "IBM Plex Mono", ui-monospace, "SF Mono", monospace;
}

@theme inline {
  --color-bg: var(--bg);
  --color-surface: var(--surface);
  --color-raised: var(--surface-raised);
  --color-line: var(--border);
  --color-line-subtle: var(--border-subtle);
  --color-ink: var(--text);
  --color-ink-2: var(--text-secondary);
  --color-ink-3: var(--text-faint);
  --color-accent: var(--accent);
  --color-accent-dim: var(--accent-dim);
  --font-ui: var(--font-ui);
  --font-mono: var(--font-mono);
}

html, body, #root { height: 100%; }
body {
  background: var(--bg);
  color: var(--text);
  font-family: var(--font-ui);
  font-size: 13px;
  line-height: 1.5;
  -webkit-font-smoothing: antialiased;
  user-select: none;
  overflow: hidden;
}
code, pre, .mono { font-family: var(--font-mono); font-size: 12.5px; }
.tnum { font-variant-numeric: tabular-nums; }

*:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
  border-radius: 4px;
}

@keyframes pulse-dot { 0%, 100% { opacity: 1; } 50% { opacity: 0.4; } }
@keyframes card-in { from { opacity: 0; transform: translateY(8px); } to { opacity: 1; transform: none; } }
.card-in { animation: card-in 200ms ease-out both; }

@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after { animation-duration: 0.01ms !important; transition-duration: 0.01ms !important; }
}

/* macOS overlay titlebar: draggable strip */
.titlebar-drag { -webkit-app-region: drag; app-region: drag; }
.titlebar-drag button, .titlebar-drag input { -webkit-app-region: no-drag; app-region: no-drag; }
```

In `apps/desktop/src/main.tsx` add imports at the top:
```tsx
import "@fontsource-variable/instrument-sans";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import "./styles/tokens.css";
```

- [ ] **Step 2: Primitives**

`apps/desktop/src/components/ui/Button.tsx`:
```tsx
import type { ButtonHTMLAttributes } from "react";

type Props = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "primary" | "ghost" | "danger";
  size?: "sm" | "md";
};

const base =
  "inline-flex items-center gap-1.5 rounded-md font-medium transition-colors duration-150 cursor-pointer disabled:opacity-40 disabled:cursor-default select-none";
const variants = {
  primary: "bg-accent text-[#06251F] hover:bg-[#3BE0CB] active:bg-[#28BFAC]",
  ghost: "text-ink-2 hover:text-ink hover:bg-raised border border-transparent",
  danger: "text-[var(--status-error)] hover:bg-[color-mix(in_srgb,var(--status-error)_10%,transparent)] border border-transparent",
} as const;
const sizes = { sm: "h-7 px-2.5 text-[12px]", md: "h-8 px-3 text-[13px]" } as const;

export function Button({ variant = "ghost", size = "md", className = "", ...rest }: Props): JSX.Element {
  return <button className={`${base} ${variants[variant]} ${sizes[size]} ${className}`} {...rest} />;
}
```

`apps/desktop/src/components/ui/StatusDot.tsx`:
```tsx
const COLOR: Record<string, string> = {
  starting: "var(--status-idle)",
  running: "var(--status-running)",
  waiting_for_input: "var(--status-waiting)",
  needs_review: "var(--status-review)",
  done: "var(--status-done)",
  errored: "var(--status-error)",
  interrupted: "var(--status-idle)",
};
const LABEL: Record<string, string> = {
  starting: "Starting",
  running: "Running",
  waiting_for_input: "Waiting on you",
  needs_review: "Needs review",
  done: "Done",
  errored: "Error",
  interrupted: "Interrupted",
};

export function StatusDot({ state, withLabel = false }: { state: string; withLabel?: boolean }): JSX.Element {
  const color = COLOR[state] ?? "var(--status-idle)";
  return (
    <span className="inline-flex items-center gap-1.5" title={LABEL[state] ?? state}>
      <span
        aria-hidden
        className="size-2 rounded-full shrink-0"
        style={{
          background: color,
          animation: state === "running" ? "pulse-dot 2s ease-in-out infinite" : undefined,
        }}
      />
      {withLabel ? <span className="text-[11px] text-ink-2">{LABEL[state] ?? state}</span> : <span className="sr-only">{LABEL[state] ?? state}</span>}
    </span>
  );
}
```

`apps/desktop/src/components/ui/Spinner.tsx`:
```tsx
import { LoaderCircle } from "lucide-react";

export function Spinner({ size = 14 }: { size?: number }): JSX.Element {
  return <LoaderCircle size={size} className="animate-spin text-ink-3" aria-label="Loading" />;
}
```

Replace `apps/desktop/src/App.tsx` with a token showcase (temporary — replaced in Task 5) rendering each Button variant, all StatusDot states with labels, sample mono text, and the type scale, so the review can see the system.

- [ ] **Step 3: Verify**

Run: `cd apps/desktop && pnpm build`
Expected: clean. Manual: `pnpm tauri dev` shows the showcase — hairline borders, teal focus rings (tab through), pulsing running dot.

- [ ] **Step 4: Commit**

```bash
git add apps/desktop/src/
git commit -m "feat(app): add design tokens and ui primitives"
```

---

### Task 4: Protocol mirror, client, and stores

**Files:**
- Create: `apps/desktop/src/lib/protocol.ts`, `apps/desktop/src/lib/client.ts`, `apps/desktop/src/stores/workspaces.ts`, `apps/desktop/src/stores/sessions.ts`, `apps/desktop/src/stores/daemon.ts`, `apps/desktop/src/stores/sessions.test.ts`, `apps/desktop/vitest.config.ts`

**Interfaces:**
- Consumes: `rpc` / `daemon_status` Tauri commands, `helm://event` + `helm://daemon` events (Task 2 contract).
- Produces:
  - `protocol.ts`: TS mirrors — `Project`, `Workspace`, `Session`, `SessionState`, `SessionEvent` (discriminated union on `type`: `message` | `tool_call` | `tool_result` | `cost` | `status` | `pty_output`), `EventEnvelope`. EXACT field names from helm-protocol (snake_case).
  - `client.ts`: typed wrappers — `listProjects()`, `createProject(input)`, `listWorkspaces(projectId)`, `createWorkspace(projectId, name)`, `archiveWorkspace(id)`, `workspaceDiffStat(id)`, `listSessions(workspaceId)`, `startSession(workspaceId, agent)`, `sendToSession(sessionId, text)`, `interruptSession(sessionId)`, `sessionEvents(sessionId, afterSeq)`, `daemonStatus()`. Every wrapper is `invoke("rpc", { method, params })` — the ONLY invoke call sites in the app.
  - `stores/sessions.ts`: Zustand store keyed by session id: `{ events: EventEnvelope[], lastSeq: number, session: Session }` with actions `ingest(envelope)` (dedupe by seq, keep sorted), `hydrate(sessionId)` (fetch `session.events` since lastSeq — used on reconnect), `applyStatus` (update session.state from status events). Pure reducer logic factored into exported functions so vitest covers them without Tauri.
  - `stores/workspaces.ts`: projects + workspaces + selection; `stores/daemon.ts`: `"up" | "down" | "connecting"` + version.
  - An `attachEventStream()` bootstrapper (in `client.ts`) that wires `listen("helm://event")` → `sessions.ingest`, `listen("helm://daemon")` → daemon store + re-`hydrate` all live sessions on `"up"` (the reconnect catch-up).

- [ ] **Step 1: Write failing store tests**

`apps/desktop/src/stores/sessions.test.ts`:
```ts
import { describe, expect, it } from "vitest";
import { ingestEnvelope, type SessionBuffer } from "./sessions";
import type { EventEnvelope } from "../lib/protocol";

const env = (seq: number, text = `m${seq}`): EventEnvelope => ({
  session_id: 1,
  seq,
  event: { type: "message", role: "assistant", text },
});

const empty = (): SessionBuffer => ({ events: [], lastSeq: 0 });

describe("ingestEnvelope", () => {
  it("appends in order and tracks lastSeq", () => {
    let buf = empty();
    buf = ingestEnvelope(buf, env(1));
    buf = ingestEnvelope(buf, env(2));
    expect(buf.events.map((e) => e.seq)).toEqual([1, 2]);
    expect(buf.lastSeq).toBe(2);
  });

  it("dedupes by seq", () => {
    let buf = empty();
    buf = ingestEnvelope(buf, env(1));
    buf = ingestEnvelope(buf, env(1, "dup"));
    expect(buf.events).toHaveLength(1);
    expect((buf.events[0].event as { text: string }).text).toBe("m1");
  });

  it("inserts out-of-order arrivals sorted", () => {
    let buf = empty();
    buf = ingestEnvelope(buf, env(2));
    buf = ingestEnvelope(buf, env(1));
    expect(buf.events.map((e) => e.seq)).toEqual([1, 2]);
    expect(buf.lastSeq).toBe(2);
  });
});
```

`apps/desktop/vitest.config.ts`:
```ts
import { defineConfig } from "vitest/config";

export default defineConfig({ test: { environment: "node", include: ["src/**/*.test.ts"] } });
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd apps/desktop && pnpm test`
Expected: FAIL — module `./sessions` / `ingestEnvelope` missing.

- [ ] **Step 3: Implement**

`apps/desktop/src/lib/protocol.ts`:
```ts
export type SessionState =
  | "starting" | "running" | "waiting_for_input" | "needs_review"
  | "errored" | "interrupted" | "done";

export interface Project {
  id: number; name: string; repo_path: string; base_branch: string; setup_script: string | null;
}
export interface Workspace {
  id: number; project_id: number; name: string; branch: string;
  worktree_path: string; base_branch: string; status: "active" | "archived";
}
export interface Session {
  id: number; workspace_id: number; agent: string;
  adapter: "structured" | "pty"; state: SessionState; resume_token: string | null;
}
export type SessionEvent =
  | { type: "message"; role: string; text: string }
  | { type: "tool_call"; id: string; name: string; input: unknown }
  | { type: "tool_result"; id: string; output: string; is_error: boolean }
  | { type: "cost"; model: string; input_tokens: number; output_tokens: number; cost_usd: number }
  | { type: "status"; state: SessionState }
  | { type: "pty_output"; data_base64: string };
export interface EventEnvelope { session_id: number; seq: number; event: SessionEvent }
```

`apps/desktop/src/lib/client.ts` — `invoke`-based wrappers exactly as listed in Interfaces (each is 2-3 lines: `return invoke("rpc", { method: "workspace.create", params: { project_id, name } }) as Promise<Workspace>`), plus:
```ts
import { listen } from "@tauri-apps/api/event";
// attachEventStream(): subscribe once from main.tsx; routes envelopes to
// useSessions.getState().ingest(...), daemon transitions to useDaemon store,
// and on "up" re-hydrates every session buffer via sessionEvents(id, lastSeq).
```

`apps/desktop/src/stores/sessions.ts` — the pure reducer + store:
```ts
import { create } from "zustand";
import type { EventEnvelope, Session, SessionState } from "../lib/protocol";

export interface SessionBuffer { events: EventEnvelope[]; lastSeq: number }

export function ingestEnvelope(buf: SessionBuffer, env: EventEnvelope): SessionBuffer {
  if (buf.events.some((e) => e.seq === env.seq)) return buf;
  const events = [...buf.events, env].sort((a, b) => a.seq - b.seq);
  return { events, lastSeq: events[events.length - 1].seq };
}
// store: buffers: Record<number, SessionBuffer>, sessions: Record<number, Session>,
// actions ingest/hydrate/applyStatus/setSessions — ingest also calls applyStatus
// when env.event.type === "status" so sidebar dots update live.
```
(Full store bodies per the Interfaces block; keep reducers pure and exported.)

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/desktop && pnpm test && pnpm build`
Expected: 3 tests PASS, build clean.

- [ ] **Step 5: Commit**

```bash
git add apps/desktop/
git commit -m "feat(app): add protocol mirror, typed client, and session stores"
```

---

### Task 5: App shell + sidebar

**Files:**
- Create: `apps/desktop/src/components/Sidebar.tsx`, `apps/desktop/src/components/NewWorkspaceDialog.tsx`, `apps/desktop/src/components/AddProjectDialog.tsx`, `apps/desktop/src/components/DaemonBanner.tsx`
- Modify: `apps/desktop/src/App.tsx`, `apps/desktop/src/main.tsx`

**Interfaces:**
- Consumes: stores + client (Task 4), primitives (Task 3).
- Produces: the app frame — left sidebar (260px, `--surface`, hairline right border) with: macOS traffic-light clearance (`titlebar-drag` strip, 38px), project sections (name + Plus icon-button), workspace rows (name, branch small in `--text-faint` mono, `StatusDot` of the workspace's latest session state, diff stat `+N −N` in `tnum` mono with `--status-done`/`--status-error` colors), selected row = `--surface-raised` bg + 2px `--accent` left inset. Main area renders the selected workspace (Task 6's `WorkspaceView`, placeholder `<EmptyState>` until then). `DaemonBanner`: slim amber strip under the titlebar when daemon store is `"down"` ("Reconnecting to helmd…"). Dialogs: AddProject (repo path, name, base branch, optional setup script — text inputs with visible labels, errors inline under fields) and NewWorkspace (name only; ⌘N opens it for the selected project; creates then selects the workspace).
- Empty states are designed, not blank: no projects → centered block with a `Compass` lucide icon (24px, `--text-faint`), "No projects yet", one primary Button "Add project". No workspace selected → "Select a workspace" hint in `--text-faint`.
- Diff stats refresh: the workspaces store exposes `refreshDiffStat(workspaceId)` (calls `workspace.diff_stat`); triggered (a) when a workspace is created/selected and (b) debounced 2s whenever a session event arrives for a session in that workspace (tool activity implies file changes). No polling loops.

- [ ] **Step 1: Build the shell** — App.tsx becomes: on mount `attachEventStream()`, load projects + workspaces into stores; layout `flex h-screen`: Sidebar + main panel. Include full JSX for Sidebar rows exactly per the Interfaces spec (this is the aesthetic centerpiece — spacing: rows h-8, px-3, gap-2; section headers 11px uppercase tracking-wide `--text-faint` with 16px top margin).

- [ ] **Step 2: Dialogs** — implement as fixed-position centered panels over a `bg-black/50` scrim (radius 10px, `--surface-raised`, 1px `--border`, shadow `0 8px 24px rgb(0 0 0 / 0.5)`, 200ms scale-from-0.97+fade enter). Escape closes; focus moves to first input on open; submit disables the button with `Spinner` while awaiting the client call; daemon error strings render in `--status-error` 12px under the form.

- [ ] **Step 3: Verify** — `pnpm build` clean; `pnpm test` green. Manual smoke against the real daemon: `pnpm tauri dev`, add the demo repo as a project, ⌘N a workspace, watch it appear with an idle dot and `+0 −0`.

- [ ] **Step 4: Commit**

```bash
git add apps/desktop/
git commit -m "feat(app): add app shell, sidebar, and project/workspace dialogs"
```

---

### Task 6: Transcript view + composer

**Files:**
- Create: `apps/desktop/src/components/WorkspaceView.tsx`, `apps/desktop/src/components/Transcript.tsx`, `apps/desktop/src/components/cards/MessageCard.tsx`, `apps/desktop/src/components/cards/ToolCard.tsx`, `apps/desktop/src/components/cards/CostTick.tsx`, `apps/desktop/src/components/Composer.tsx`
- Modify: `apps/desktop/src/App.tsx`

**Interfaces:**
- Consumes: session buffers from the store; client lifecycle calls.
- Produces:
  - `WorkspaceView`: header row (workspace name 15px/600, branch mono `--text-faint`, live `StatusDot withLabel`, right-aligned ghost Buttons: Interrupt when running, Archive) + session area. If the workspace has no session: centered start block — agent picker (segmented control: `claude` / `codex` / any config agent later) + primary "Start session". One session per workspace in this plan (tabs are Plan 5).
  - `Transcript`: scrollable column (max-width 760px centered, 16px gutters, 12px between cards), auto-follow: sticks to bottom unless the user scrolled up >80px (then a "Jump to latest ↓" pill, bottom-center, `--surface-raised` + border, appears with fade). Renders from the session buffer:
    - `message` role=assistant → `MessageCard`: no bubble — 13px `--text` prose block with a 2px `--border-subtle` left rule; role=user → right-aligned block, `--surface-raised` rounded-10 padded card max-w-[85%]; role=system → centered 11px `--text-faint` italic line.
    - `tool_call` + its matching `tool_result` (pair by `id`) → one `ToolCard`: rounded-10 `--surface` card, header row (chevron, Lucide `Terminal` icon 14px, tool name 12px/500 mono, status: spinner while unpaired / `Check` in `--status-done` / `X` in `--status-error`), collapsed by default to header + first line of input `command` (mono 12px `--text-secondary`, single line ellipsis); expanding (150ms grid-rows) reveals full input JSON and result output in a `pre` (mono 12px, max-h-64 overflow-auto, `--bg` inset panel).
    - `cost` → `CostTick`: hairline-separated centered caption `"$0.0234 · 1.2k in / 340 out · claude-fable-5"` 11px `--text-faint` tnum.
    - `status` → thin centered divider with label ("Running…", "Waiting for input") 11px; running one shows inline pulsing dot.
    - `pty_output` in a structured session (shouldn't happen) → ignored.
    - New cards animate `card-in`; when a batch arrives (hydrate), stagger by 30ms capped at 10 items — the rest render instantly (no 5-second cascades).
  - `Composer`: bottom-pinned within the view (not the window), `--surface-raised` rounded-xl border container 8px above bottom; auto-growing textarea (max 6 lines, mono OFF — user prose), placeholder "Message {agent}…"; ⌘Enter sends (Enter inserts newline — this is a desktop tool); right side: send IconButton (`ArrowUp` in a filled accent circle, disabled+dim when empty or session not startable); while `running`: composer input disabled with an inline "agent is working — ⎋ to interrupt" 11px hint, Escape triggers interrupt.
- All lifecycle calls optimistic-free: fire client call, let daemon events update state (single source of truth).

- [ ] **Step 1: Implement per the interface spec** (full component code — pairing logic for tool cards lives in a pure exported `pairToolEvents(events)` helper).

- [ ] **Step 2: Unit-test the pairing helper** — `pairToolEvents` groups call+result by id, keeps unpaired calls as pending, preserves transcript order. 3 vitest cases in `apps/desktop/src/components/cards/toolPairing.test.ts`.

- [ ] **Step 3: Verify** — `pnpm test && pnpm build` clean. Manual smoke against real daemon + real `claude` in a scratch project: start session, send "run echo hi and reply done", watch ToolCard pair up live, CostTick lands, composer re-enables on waiting_for_input.

- [ ] **Step 4: Commit**

```bash
git add apps/desktop/
git commit -m "feat(app): add structured transcript, tool cards, and composer"
```

---

### Task 7: PTY terminal pane

**Files:**
- Create: `apps/desktop/src/components/TerminalPane.tsx`
- Modify: `apps/desktop/src/components/WorkspaceView.tsx`

**Interfaces:**
- Consumes: session buffer (pty_output events), client `sendToSession`.
- Produces: for sessions with `adapter === "pty"`, `WorkspaceView` renders `TerminalPane` instead of Transcript+Composer: an @xterm/xterm terminal (theme mapped from tokens: background `--bg`, foreground `--text`, cursor `--accent`, selection `--accent-dim`; fontFamily `--font-mono` 12.5px), FitAddon on resize (ResizeObserver), replaying all `pty_output` events (base64 → bytes via `atob` + `Uint8Array`) in seq order and writing new ones as they arrive (track lastWrittenSeq in a ref); xterm `onData` → `sendToSession(sessionId, data)` — raw keystrokes pass through (the daemon's send path adds "\n" ONLY for pty... **it appends to every send**; keystrokes must NOT get extra newlines — see note below). Terminal is focusable; the same header (status, Interrupt) stays above.
- **Protocol note (resolve during implementation):** `send_to_session` appends `"\n"` for PTY sessions (Phase 3 Task 6). For character-at-a-time terminal input that corrupts the stream. The fix belongs daemon-side and is IN SCOPE for this task: change `send_to_session` to append NOTHING for either adapter, and move newline responsibility to callers — the `Composer` path (`client.sendToSession`) appends `"\n"` itself when the session is PTY, while `TerminalPane.onData` sends raw bytes verbatim.
  **Exact Rust test updates this requires** (cat is line-buffered; without the daemon-side append these would hang):
  - `crates/helm-core/src/engine.rs` `start_send_checkpoint_and_done_lifecycle`: change `send_to_session(session.id, "ping-pong")` → `send_to_session(session.id, "ping-pong\n")` (the later `"\u{4}"` then hits an empty line buffer and is a clean EOF).
  - `crates/helm-core/src/engine.rs` `restore_checkpoint_reverts_worktree_file`: `"turn1"` → `"turn1\n"` (checkpoint behavior unchanged; keeps the PTY stream sane).
  - `crates/helmd/tests/rpc.rs` `full_session_lifecycle_over_socket`: `"text": "over-the-wire"` → `"over-the-wire\n"` (the pty_output assertion itself would pass on input echo alone, but keep the stream line-clean).
  Run the full Rust workspace suite after.

- [ ] **Step 1: Daemon-side newline change + Rust tests green** (`cargo test --workspace`).
- [ ] **Step 2: TerminalPane implementation** per spec (import `@xterm/xterm/css/xterm.css`).
- [ ] **Step 3: Manual smoke** — config a `pty` agent (e.g. plain `zsh` via config.toml or `cat`), start it, type interactively, see live echo; Interrupt sends ctrl-c.
- [ ] **Step 4: Verify** — `pnpm build`, `pnpm test`, `cargo test --workspace`, clippy all green.
- [ ] **Step 5: Commit**

```bash
git add apps/desktop/ crates/
git commit -m "feat(app): add xterm pty pane and raw-byte send path"
```

---

### Task 7b: Session tabs — many sessions per workspace

**Files:**
- Create: `apps/desktop/src/components/SessionTabs.tsx`
- Modify: `apps/desktop/src/components/WorkspaceView.tsx`, `apps/desktop/src/stores/workspaces.ts` (or sessions store — implementer's call, one owner), `crates/helm-core/src/config.rs` (+ its tests)
- Test: extend `apps/desktop/src/stores/sessions.test.ts` (selection reducer), `crates/helm-core/src/config.rs` tests

**Interfaces:**
- Consumes: everything from Tasks 4–7.
- Produces (the Superset-style model — one worktree, unlimited tabs):
  - **Engine:** `HelmConfig::default()` gains a third builtin: `AgentDef { name: "shell", command: $SHELL-or-"zsh", args: ["-l"], adapter: Pty }` — resolve `$SHELL` at config load (`std::env::var("SHELL")`). Update `missing_file_yields_defaults` to assert it. A "Terminal" tab is simply `session.start(workspace_id, "shell")`.
  - **Tab strip** in `WorkspaceView`, replacing the single-session assumption: 32px row under the header, above the session body. Each open session = one tab: 13px label (agent name), 14px lucide icon by kind (`MessageSquare` structured / `Terminal` pty), `StatusDot` (no label — the dot is enough at tab size), max-width 160px with truncation. Active tab: `--text` label + 2px `--accent` underline (inactive: `--text-secondary`, hover `--text`). Tabs button-role with `aria-selected`, keyboard: ⌘1-9 selects tab N, ⌘T opens the new-tab menu.
  - **New-tab menu** (the `Plus` at the strip's right edge): popover (raised surface, border, shadow, 150ms scale+fade) listing `Claude` (structured), `Codex` (structured), `Terminal` (shell pty) — each row: icon + name + 11px faint description ("stream-json agent" / "your shell in this worktree"). Selecting calls `startSession(workspaceId, agent)` and activates the new tab when the session lands in the store.
  - **Selection state:** `activeSessionByWorkspace: Record<number, number>` with a pure exported reducer (`selectSession`, auto-select rules: newest session on create, first on load, next-remaining if active disappears) — vitest the reducer (3 cases).
  - **Body:** the active tab renders `Transcript`+`Composer` (structured) or `TerminalPane` (pty), keyed by session id so per-session scroll/stagger state resets cleanly. Inactive sessions keep streaming into their store buffers (already true — events are global); their tab dots update live.
  - **Sidebar dot** now reflects the "most attention-worthy" session across the workspace's sessions (priority: errored > waiting_for_input > needs_review > running > others) — pure helper + 2 vitest cases.
- The workspace header's Interrupt button moves into per-tab context: it interrupts the ACTIVE session only.

- [ ] **Step 1: Engine `shell` builtin (TDD)** — config.rs default + test assert (`cargo test -p helm-core config`), clippy clean.
- [ ] **Step 2: Selection reducer + sidebar-priority helper (TDD)** — vitest cases first, then implement.
- [ ] **Step 3: Tab strip + new-tab menu + body switching** per the Interfaces spec.
- [ ] **Step 4: Verify** — `pnpm test && pnpm build && cargo test --workspace` green. Manual smoke: one workspace with a Claude tab + a Terminal tab + a second Claude tab, all live simultaneously; ⌘1/⌘2 switching; sidebar dot shows the priority state. Screenshot to `.superpowers/sdd/task-7b-smoke.png`.
- [ ] **Step 5: Commit**

```bash
git add apps/desktop/ crates/helm-core/
git commit -m "feat(app): add session tabs with shell terminal support"
```

---

### Task 7c: Changes panel — the right-side review pane

**Files:**
- Create: `apps/desktop/src/components/ChangesPanel.tsx`
- Modify: `crates/helm-core/src/worktree.rs`, `crates/helm-core/src/engine.rs`, `crates/helmd/src/server.rs`, `crates/helm-protocol/src/domain.rs`, `apps/desktop/src/lib/protocol.ts`, `apps/desktop/src/lib/client.ts`, `apps/desktop/src/App.tsx`
- Test: worktree/engine/helmd Rust tests + `crates/helmd/tests/rpc.rs`

**Interfaces:**
- Consumes: existing `git::run`, diff-stat plumbing, the debounced refresh trigger from Task 4.
- Produces (Superset-style right panel — file list first; hunk-level diff viewing is Plan 5):
  - **Protocol:** `FileChange { path: String, additions: u32, deletions: u32, kind: String /* "modified"|"added"|"deleted"|"renamed"|"untracked" */ }` (Rust + TS mirror).
  - **Engine:** `WorktreeManager::changed_files(worktree, base) -> Vec<FileChange>` — union of `git diff --numstat --name-status <base>...HEAD`, `git diff --numstat --name-status HEAD` (staged+unstaged vs HEAD), and untracked files (`ls-files --others --exclude-standard`, line counts as additions, kind "untracked"); merged per path (committed+uncommitted summed), ordered by path. TDD with a temp repo covering modified/added/deleted/untracked. `Engine::workspace_changed_files(workspace_id)` + helmd `workspace.changed_files {workspace_id}` → `[FileChange]` with an rpc.rs test.
  - **UI:** right panel, 300px, `--surface`, hairline LEFT border, collapsible (⌘⇧C + a `PanelRight` icon-button in the workspace header; collapsed state remembered in a store). Header: "Changes" 11px uppercase faint + total `+N −N` tnum badge + refresh icon-button. Body: files grouped by directory (group header = dirname, 11px faint mono, ellipsis-middle for long paths); each row (h-7): kind icon 14px (lucide: `FilePen` modified / `FilePlus2` added / `FileMinus2` deleted / `FileQuestion` untracked, colored `--status-*`: waiting/done/error/idle respectively), filename 12.5px mono, right-aligned `+N −N` tnum 11px. Rows hover `--surface-raised`; click = no-op v1 (Plan 5 opens the diff). Empty state: "No changes yet" + faint hint. Refresh triggers: same debounced session-event trigger as diff stat + on panel open + manual refresh button.
  - Sidebar diff-stat pill and panel totals come from the same store data (one fetch, two renders).

- [ ] **Step 1: Rust — `changed_files` (TDD: worktree test with modified+added+deleted+untracked)** → engine method → helmd arm + rpc.rs test; `cargo test --workspace` + clippy green.
- [ ] **Step 2: TS mirror + client wrapper + store slice (fetch/cached-by-workspace, debounced refresh shared with diff stat).**
- [ ] **Step 3: ChangesPanel UI per spec; wire into App layout (sidebar | main | changes).**
- [ ] **Step 4: Verify** — full Rust + `pnpm test` + `pnpm build`; manual smoke: agent edits files → panel populates live within the debounce window; screenshot to `.superpowers/sdd/task-7c-smoke.png`.
- [ ] **Step 5: Commit** — `feat(app): add changes panel with per-file diff stats`

---

### Task 8: Polish pass + verification + docs

**Files:**
- Modify: touched components as needed, `README.md`

**Interfaces:** consumes everything; produces the dogfoodable v0.1 app.

- [ ] **Step 0: Layout upgrade toward the Superset reference** (user-provided screenshot; keep Helm's own design language — tokens, Instrument Sans, teal — while adopting the structure):
  - Sidebar: add a pinned footer row (`Settings` gear icon + label, ghost style, opens nothing yet — disabled with tooltip "Coming soon"); tighten project sections; workspace rows gain the branch on a second line ONLY when the name truncates (else inline).
  - Workspace top bar: becomes a real bar (h-12, hairline bottom border): workspace name + branch left, StatusDot withLabel center-left, right cluster = Changes-panel toggle, Interrupt (contextual), Archive.
  - Main column: session tab strip (Task 7b) sits directly under the top bar, Superset-style.
  - Transcript/composer and TerminalPane fill the remaining height cleanly (no double scrollbars, composer never overlaps content).
- [ ] **Step 1: Polish checklist** (each item is concrete and reviewable):
  - Transcript: collapse consecutive duplicate status dividers (two `Running…` in a row render once); composer disabled on terminal session states (`done`/`errored`/`interrupted`) with a "Session ended — start a new tab" hint; send failure restores the composer text + shows an inline error; StatusDot inside the running divider drops its sr-only duplicate (visible label already present).
  - Tabs: unread indicator — an inactive tab whose session receives new events shows a small `--accent` dot next to its StatusDot (cleared when the tab is activated); pure helper + vitest case. (Split panes — multiple sessions visible at once, per the user's Superset reference — are Plan 5's headline, NOT this phase.)
  - Escape precedence, once and for all: Composer's Escape-to-interrupt must defer to ANY open overlay — `[role="dialog"]` AND `[role="menu"]` (the new-tab popover currently collides); extract a shared `overlayOpen()` helper so future overlays inherit the rule. Popover gets focus restore to its trigger on close.
  - Keyboard handler hygiene: `useCallback` the ⌘1-9/⌘T handlers (currently re-subscribed every render).
  - Engine: `create_workspace` rejects empty/whitespace-only names with `CoreError::Setup("workspace name cannot be empty")` + one test (raw-RPC clients can currently seed nameless workspaces — surfaced as phantom sidebar rows).
  - Cleanup: remove the now-dead `workspace.diff_stat` RPC arm + `Engine::workspace_diff_stat` (frontend derives totals from `changed_files`) and their tests.
  - Window: `titleBarStyle: Overlay` verified — sidebar top strip drags the window; no dead zones.
  - Keyboard: ⌘N new workspace, ⌘Enter send, ⎋ interrupt (when running) — all registered via one `useHotkeys` hook (plain keydown listener util, no dep).
  - Empty/edge states: daemon down → banner + disabled composer with explanatory hint; session `errored` → red status divider in transcript with the state label; workspace archive confirm dialog ("Type the workspace name to confirm" NOT required — simple confirm with danger Button).
  - Motion audit: stagger caps respected, reduced-motion verified (toggle System Settings → Accessibility), no layout-shifting animations (transform/opacity only).
  - A11y sweep: every icon-only button has `aria-label`; tab order sidebar → header → transcript → composer; focus ring visible on all of them.
  - Density audit: sidebar rows 32px, transcript max-width 760, consistent 4px-rhythm paddings — screenshot and eyeball against the design-system section.
- [ ] **Step 2: Full verification** — `pnpm test && pnpm build && cargo fmt --check && cargo clippy --workspace -- -D warnings && cargo test --workspace` all green.
- [ ] **Step 3: Live end-to-end dogfood** — real daemon, real repo, real claude: create project → workspace → structured session → send a small task ("add a comment to README") → watch tool cards → check the diff stat updates in the sidebar → interrupt → archive. Capture a screenshot (`screencapture -w` on the app window) to `docs/assets/helm-v0.1.png` and record the flow in the task report.
- [ ] **Step 4: README** — replace Status line: `**Status:** pre-alpha. Engine, PTY + structured sessions, and the desktop app core (workspace sidebar, live transcript, terminal pane) work; diff review, board view, and notifications are in progress.` Add a "Desktop app" section: `cd apps/desktop && pnpm install && pnpm tauri dev` (requires the workspace's Rust toolchain; helmd is auto-spawned from PATH or $HELMD_BIN). Embed the screenshot.
- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "feat(app): polish pass, dogfood verification, and docs"
```

---

## Done means

- `pnpm test`, `pnpm build`, `cargo test --workspace`, clippy all green.
- Launching Helm.app (dev) auto-connects/spawns helmd, lists projects, and the full loop works: new workspace → start claude → send → structured cards stream in live → cost ticks → interrupt → archive — plus an interactive PTY session in the same UI.
- The UI matches the design system: token-only colors, Instrument Sans + IBM Plex Mono, hairline borders, phosphor-teal accent, pulsing status dots, staggered card entrances, reduced-motion safe, keyboard-first.
- Plan 5 (diff review panel, board view, notifications, cost HUD, session tabs, permission prompts) builds on these stores/components without rework.
