use super::claude_parser::ClaudeParser;
use super::AdapterMsg;
use crate::{CoreError, Engine};
use helm_protocol::{SessionEvent, SessionState};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

/// Spawn a long-lived bidirectional Claude Code process in structured mode.
/// One process serves the whole session; each Write is one user turn.
// The adapter spawn contract threads the full session context (engine, ids,
// command, resume token, model/effort, exit hook) as positional args; grouping
// them into a struct would only add indirection for a single call site.
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    engine: Arc<Engine>,
    session_id: i64,
    worktree: PathBuf,
    command: String,
    extra_args: Vec<String>,
    resume: Option<String>,
    _model: Option<String>,
    _effort: Option<String>,
    on_exit: Box<dyn FnOnce(bool) + Send>,
) -> Result<mpsc::UnboundedSender<AdapterMsg>, CoreError> {
    let mut cmd = tokio::process::Command::new(&command);
    cmd.args([
        "--print",
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--verbose",
    ]);
    if let Some(token) = &resume {
        cmd.args(["--resume", token]);
    }
    cmd.args(&extra_args)
        .current_dir(&worktree)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::Setup(format!("spawn {command} failed: {e}")))?;
    let mut stdin = child.stdin.take().expect("stdin piped");
    let stdout = child.stdout.take().expect("stdout piped");

    // A freshly spawned claude process in stream-json input mode is idle,
    // waiting for the first user message on stdin — it is NOT working yet.
    // Start in WaitingForInput so the composer is enabled; the Write handler
    // below flips to Running for the duration of each turn.
    engine.emit(
        session_id,
        SessionEvent::Status {
            state: SessionState::WaitingForInput,
        },
    )?;
    engine.set_session_state(session_id, SessionState::WaitingForInput)?;

    let (in_tx, mut in_rx) = mpsc::unbounded_channel::<AdapterMsg>();

    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        let mut parser = ClaudeParser::new();
        let mut on_exit = Some(on_exit);
        // Once all senders drop, `in_rx.recv()` returns `None` immediately and
        // forever. Disable the recv arm after the first `None` so the loop does
        // not busy-spin while draining stdout to EOF.
        let mut channel_open = true;
        loop {
            tokio::select! {
                msg = in_rx.recv(), if channel_open => match msg {
                    Some(AdapterMsg::Write(text)) => {
                        let user_line = serde_json::json!({
                            "type": "user",
                            "message": { "role": "user", "content": [{ "type": "text", "text": text }] }
                        });
                        let payload = format!("{user_line}\n");
                        if stdin.write_all(payload.as_bytes()).await.is_err() {
                            // process gone; drain to EOF below
                            continue;
                        }
                        let _ = engine.emit(session_id, SessionEvent::Status { state: SessionState::Running });
                        let _ = engine.set_session_state(session_id, SessionState::Running);
                    }
                    Some(AdapterMsg::Interrupt) | Some(AdapterMsg::Kill) => {
                        let _ = child.start_kill();
                        // keep looping: drain stdout until EOF, then reap below
                    }
                    Some(AdapterMsg::SetModelEffort { .. }) => {}
                    None => {
                        // All senders dropped: kill once, then stop polling recv.
                        channel_open = false;
                        let _ = child.start_kill();
                    }
                },
                line = lines.next_line() => match line {
                    Ok(Some(l)) => {
                        let parsed = parser.parse_line(&l);
                        for event in parsed.events {
                            let _ = engine.emit(session_id, event);
                        }
                        if let Some(sid) = parsed.session_id {
                            let _ = engine.set_session_resume_token(session_id, &sid);
                        }
                        if parsed.turn_ended {
                            let _ = engine.emit(session_id, SessionEvent::Status { state: SessionState::WaitingForInput });
                            let _ = engine.set_session_state(session_id, SessionState::WaitingForInput);
                        }
                    }
                    Ok(None) | Err(_) => break, // stdout EOF: process exiting
                },
            }
        }
        let success = child.wait().await.map(|s| s.success()).unwrap_or(false);
        if let Some(f) = on_exit.take() {
            f(success);
        }
    });

    Ok(in_tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::AdapterMsg;
    use crate::{Engine, HelmConfig};
    use helm_protocol::{AdapterMode, SessionEvent, SessionState};
    use std::process::Command as StdCommand;
    use std::sync::Arc;
    use std::time::Duration;

    fn temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let sh = |args: &[&str]| {
            let out = StdCommand::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success());
        };
        sh(&["init", "-b", "main"]);
        sh(&["config", "user.email", "t@t"]);
        sh(&["config", "user.name", "T"]);
        std::fs::write(dir.path().join("f"), "x").unwrap();
        sh(&["add", "."]);
        sh(&["commit", "-m", "init"]);
        dir
    }

    /// Fake claude: prints init, then per stdin line replays one assistant+result turn.
    /// Also dumps its argv to args.txt so the test can assert the flags.
    /// The output dir is BAKED INTO the script (no env vars — parallel tests
    /// in one process would race on std::env::set_var).
    fn write_fake_claude(dir: &std::path::Path) -> std::path::PathBuf {
        let script = dir.join("fake-claude.sh");
        std::fs::write(&script, format!(r#"#!/bin/sh
printf '%s\n' "$@" > "{out}/args.txt"
echo '{{"type":"system","subtype":"init","session_id":"sess-fake-1","model":"claude-fable-5"}}'
while read -r _line; do
  echo '{{"type":"assistant","message":{{"model":"claude-fable-5","content":[{{"type":"text","text":"hello from fake"}}],"usage":{{"input_tokens":1,"output_tokens":2}}}}}}'
  echo '{{"type":"result","subtype":"success","result":"hello from fake","total_cost_usd":0.01,"usage":{{"input_tokens":1,"output_tokens":2}},"session_id":"sess-fake-1","num_turns":1}}'
done
"#, out = dir.display())).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();
        script
    }

    async fn wait_for<F: Fn(&[helm_protocol::EventEnvelope]) -> bool>(
        engine: &Engine,
        sid: i64,
        pred: F,
    ) -> Vec<helm_protocol::EventEnvelope> {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let events = engine.events_since(sid, 0).unwrap();
                if pred(&events) {
                    return events;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("timed out")
    }

    #[tokio::test]
    async fn full_turn_lifecycle_with_fake_claude() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(
            Engine::new(
                &dir.path().join("db"),
                dir.path().join("wt"),
                HelmConfig::default(),
            )
            .unwrap(),
        );
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "cl").await.unwrap();
        let s = engine
            .create_session(w.id, "claude", AdapterMode::Structured)
            .unwrap();
        let script = write_fake_claude(dir.path());

        let (done_tx, done_rx) = std::sync::mpsc::channel::<bool>();
        let tx = spawn(
            engine.clone(),
            s.id,
            std::path::PathBuf::from(&w.worktree_path),
            script.to_string_lossy().to_string(),
            vec![],
            Some("resume-me".into()),
            None,
            None,
            Box::new(move |ok| {
                let _ = done_tx.send(ok);
            }),
        )
        .unwrap();

        // A freshly spawned structured session starts in WaitingForInput
        // (idle, composer enabled) — assert that before sending a turn.
        let initial = wait_for(&engine, s.id, |evs| {
            evs.iter().any(|e| {
                matches!(
                    &e.event,
                    SessionEvent::Status {
                        state: SessionState::WaitingForInput
                    }
                )
            })
        })
        .await;
        assert!(initial
            .iter()
            .all(|e| !matches!(&e.event, SessionEvent::Message { .. })));

        tx.send(AdapterMsg::Write("do the thing".into())).unwrap();

        // The turn produces the assistant message; wait for it directly (the
        // post-turn WaitingForInput is now the *second* such status).
        let events = wait_for(&engine, s.id, |evs| {
            evs.iter().any(
                |e| matches!(&e.event, SessionEvent::Message { text, .. } if text == "hello from fake"),
            )
        })
        .await;
        assert!(events
            .iter()
            .any(|e| matches!(&e.event, SessionEvent::Cost { cost_usd, .. } if *cost_usd > 0.0)));

        // resume token persisted from the init event
        let session = engine.list_sessions(w.id).unwrap().remove(0);
        assert_eq!(session.resume_token.as_deref(), Some("sess-fake-1"));
        assert_eq!(session.state, SessionState::WaitingForInput);

        // flags: structured mode + resume passed through
        let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
        assert!(args.contains("--output-format"));
        assert!(args.contains("stream-json"));
        assert!(args.contains("--resume"));
        assert!(args.contains("resume-me"));

        tx.send(AdapterMsg::Kill).unwrap();
        let ok = tokio::task::spawn_blocking(move || done_rx.recv_timeout(Duration::from_secs(10)))
            .await
            .unwrap()
            .expect("on_exit called");
        // killed => non-success is fine; the engine's on_exit decides final state
        let _ = ok;
    }

    /// Dropping the sender (channel close) must terminate the task and fire
    /// `on_exit` exactly once. This exercises the `None` recv arm that used to
    /// busy-spin: close -> start_kill -> stdout EOF -> wait -> on_exit.
    #[tokio::test]
    async fn dropped_sender_fires_on_exit() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(
            Engine::new(
                &dir.path().join("db"),
                dir.path().join("wt"),
                HelmConfig::default(),
            )
            .unwrap(),
        );
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine.create_workspace(p.id, "cl").await.unwrap();
        let s = engine
            .create_session(w.id, "claude", AdapterMode::Structured)
            .unwrap();
        let script = write_fake_claude(dir.path());

        let (done_tx, done_rx) = std::sync::mpsc::channel::<bool>();
        let tx = spawn(
            engine.clone(),
            s.id,
            std::path::PathBuf::from(&w.worktree_path),
            script.to_string_lossy().to_string(),
            vec![],
            None,
            None,
            None,
            Box::new(move |ok| {
                let _ = done_tx.send(ok);
            }),
        )
        .unwrap();

        tx.send(AdapterMsg::Write("do the thing".into())).unwrap();

        wait_for(&engine, s.id, |evs| {
            evs.iter().any(|e| {
                matches!(
                    &e.event,
                    SessionEvent::Status {
                        state: SessionState::WaitingForInput
                    }
                )
            })
        })
        .await;

        // Close the channel instead of sending Kill: hits the `None` recv arm.
        drop(tx);

        let ok = tokio::task::spawn_blocking(move || done_rx.recv_timeout(Duration::from_secs(10)))
            .await
            .unwrap()
            .expect("on_exit called after channel close");
        let _ = ok;
    }
}
