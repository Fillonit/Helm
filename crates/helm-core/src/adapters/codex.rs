use super::codex_parser;
use super::AdapterMsg;
use crate::{CoreError, Engine};
use helm_protocol::{SessionEvent, SessionState};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

/// Turn-based Codex adapter: one `codex exec --json` child per user turn,
/// continued across turns with `codex exec resume <thread_id> --json`.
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
    // Intentionally unused: codex reads the live model/effort from the store each
    // turn via engine.get_session (authoritative), so spawn-time values would be
    // stale. Kept in the signature for parity with the claude adapter.
    _model: Option<String>,
    _effort: Option<String>,
    on_exit: Box<dyn FnOnce(bool) + Send>,
) -> Result<mpsc::UnboundedSender<AdapterMsg>, CoreError> {
    engine.emit(
        session_id,
        SessionEvent::Status {
            state: SessionState::WaitingForInput,
        },
    )?;
    let _ = engine.set_session_state(session_id, SessionState::WaitingForInput);

    let (in_tx, mut in_rx) = mpsc::unbounded_channel::<AdapterMsg>();

    tokio::spawn(async move {
        let mut thread_id: Option<String> = resume;
        let mut killed = false;

        'session: while let Some(msg) = in_rx.recv().await {
            let text = match msg {
                AdapterMsg::Write(text) => text,
                AdapterMsg::Interrupt => continue, // nothing running while idle
                AdapterMsg::SetModelEffort { .. } => continue, // read from store per turn
                AdapterMsg::Resize { .. } => continue, // PTY-only
                AdapterMsg::Kill => break 'session,
            };

            // Read the session's CURRENT model/effort fresh each turn so a
            // mid-session `session.set_model` takes effect on the next child
            // launch (Codex spawns a new process per turn; no restart needed).
            let (model, effort) = match engine.get_session(session_id) {
                Ok(s) => (s.model, s.effort),
                Err(_) => (None, None),
            };

            let mut cmd = tokio::process::Command::new(&command);
            match &thread_id {
                Some(t) => {
                    cmd.args(["exec", "resume", t, "--json"]);
                }
                None => {
                    cmd.args(["exec", "--json"]);
                }
            }
            cmd.args(&extra_args);
            if let Some(m) = &model {
                cmd.args(["-m", m]);
            }
            if let Some(e) = &effort {
                cmd.args(["-c", &format!("model_reasoning_effort={e}")]);
            }
            cmd.arg(&text)
                .current_dir(&worktree)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    let _ = engine.emit(
                        session_id,
                        SessionEvent::Message {
                            role: "system".into(),
                            text: format!("failed to start codex turn: {e}"),
                        },
                    );
                    continue;
                }
            };
            let _ = engine.emit(
                session_id,
                SessionEvent::Status {
                    state: SessionState::Running,
                },
            );
            let _ = engine.set_session_state(session_id, SessionState::Running);

            let stdout = child.stdout.take().expect("stdout piped");
            let mut lines = BufReader::new(stdout).lines();
            // Once all senders drop, `in_rx.recv()` returns `None` immediately and
            // forever. Disable the recv arm after the first `None` so the turn loop
            // does not busy-spin (re-killing the child) while draining stdout to EOF.
            let mut channel_open = true;
            // Set when this turn's child is killed by an Interrupt (not a Kill /
            // channel close). The session stays alive, so record the abort in the
            // transcript before returning to WaitingForInput.
            let mut turn_interrupted = false;
            'turn: loop {
                tokio::select! {
                    msg = in_rx.recv(), if channel_open => match msg {
                        Some(AdapterMsg::Interrupt) => { turn_interrupted = true; let _ = child.start_kill(); }
                        Some(AdapterMsg::Kill) => { let _ = child.start_kill(); killed = true; }
                        None => {
                            // All senders dropped: kill once, stop polling recv, and
                            // end the session after this turn drains.
                            channel_open = false;
                            killed = true;
                            let _ = child.start_kill();
                        }
                        Some(AdapterMsg::Write(_)) => {
                            let _ = engine.emit(session_id, SessionEvent::Message {
                                role: "system".into(),
                                text: "turn in progress; wait for it to finish".into(),
                            });
                        }
                        Some(AdapterMsg::SetModelEffort { .. }) => {}
                        Some(AdapterMsg::Resize { .. }) => {}
                    },
                    line = lines.next_line() => match line {
                        Ok(Some(l)) => {
                            let parsed = codex_parser::parse_line(&l);
                            for event in parsed.events {
                                let _ = engine.emit(session_id, event);
                            }
                            if let Some(t) = parsed.thread_id {
                                let _ = engine.set_session_resume_token(session_id, &t);
                                thread_id = Some(t);
                            }
                        }
                        Ok(None) | Err(_) => break 'turn, // turn's child exited
                    },
                }
            }
            let _ = child.wait().await;
            if killed {
                break 'session;
            }
            if turn_interrupted {
                let _ = engine.emit(
                    session_id,
                    SessionEvent::Message {
                        role: "system".into(),
                        text: "turn interrupted".into(),
                    },
                );
            }
            let _ = engine.emit(
                session_id,
                SessionEvent::Status {
                    state: SessionState::WaitingForInput,
                },
            );
            let _ = engine.set_session_state(session_id, SessionState::WaitingForInput);
        }

        // Codex has no long-lived process: reaching here (Kill or channel closed)
        // is a clean session end; the engine's on_exit maps interrupt intent.
        on_exit(true);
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

    /// Fake codex: appends argv to calls.log, emits a canned turn.
    /// Output dir baked into the script — no env vars (parallel-test safety).
    fn write_fake_codex(dir: &std::path::Path) -> std::path::PathBuf {
        let script = dir.join("fake-codex.sh");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
printf '%s\n' "$*" >> "{out}/calls.log"
echo '{{"type":"thread.started","thread_id":"thread-fake-9"}}'
echo '{{"type":"turn.started"}}'
echo '{{"type":"item.completed","item":{{"id":"item_0","type":"agent_message","text":"codex says hi"}}}}'
echo '{{"type":"turn.completed","usage":{{"input_tokens":10,"cached_input_tokens":0,"output_tokens":5,"reasoning_output_tokens":0}}}}'
"#,
                out = dir.display()
            ),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();
        script
    }

    /// Slow fake codex: starts the thread, then sleeps so the turn is in-flight
    /// long enough for the test to drop the sender mid-turn before any lines land.
    fn write_slow_fake_codex(dir: &std::path::Path) -> std::path::PathBuf {
        let script = dir.join("slow-fake-codex.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
echo '{"type":"thread.started","thread_id":"thread-fake-9"}'
echo '{"type":"turn.started"}'
sleep 5
echo '{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"codex says hi"}}'
echo '{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":0,"output_tokens":5,"reasoning_output_tokens":0}}'
"#,
        )
        .unwrap();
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

    async fn wait_file_lines(path: std::path::PathBuf, n: usize) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let count = std::fs::read_to_string(&path)
                    .map(|s| s.lines().count())
                    .unwrap_or(0);
                if count >= n {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("file line count not reached");
    }

    #[tokio::test]
    async fn codex_turns_pass_current_model_and_effort() {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        let script = write_fake_codex(dir.path());
        let dir2 = tempfile::tempdir().unwrap();
        let engine = Arc::new(
            Engine::new(
                &dir2.path().join("db"),
                dir2.path().join("wt"),
                HelmConfig::default(),
            )
            .unwrap(),
        );
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "cx", "helm/cx", "main")
            .await
            .unwrap();
        let s = engine
            .create_session(w.id, "codex", AdapterMode::Structured)
            .unwrap();
        // Seed the session row with the initial model/effort so turn 1 reads them
        // from the store (create_session wrapper is 3-arg; this sets the columns).
        engine
            .set_session_model_effort(s.id, Some("gpt-5-codex".into()), Some("low".into()))
            .await
            .unwrap();

        let (done_tx, _rx) = std::sync::mpsc::channel::<bool>();
        let tx = spawn(
            engine.clone(),
            s.id,
            std::path::PathBuf::from(&w.worktree_path),
            script.to_string_lossy().to_string(),
            vec![],
            None,
            Some("gpt-5-codex".into()),
            Some("low".into()),
            Box::new(move |ok| {
                let _ = done_tx.send(ok);
            }),
        )
        .unwrap();

        tx.send(AdapterMsg::Write("turn1".into())).unwrap();
        wait_file_lines(dir.path().join("calls.log"), 1).await;
        // change model/effort on the session, then a second turn
        engine
            .set_session_model_effort(s.id, Some("gpt-5".into()), Some("high".into()))
            .await
            .unwrap();
        // wait for turn 1 to finish (back to WaitingForInput) before turn 2
        wait_for(&engine, s.id, |evs| {
            evs.iter()
                .filter(|e| {
                    matches!(
                        &e.event,
                        SessionEvent::Status {
                            state: SessionState::WaitingForInput
                        }
                    )
                })
                .count()
                >= 2
        })
        .await;
        tx.send(AdapterMsg::Write("turn2".into())).unwrap();
        wait_file_lines(dir.path().join("calls.log"), 2).await;

        let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert!(
            lines[0].contains("-m gpt-5-codex") && lines[0].contains("model_reasoning_effort=low"),
            "turn 1 call: {}",
            lines[0]
        );
        assert!(
            lines[1].contains("-m gpt-5") && lines[1].contains("model_reasoning_effort=high"),
            "turn 2 call: {}",
            lines[1]
        );

        tx.send(AdapterMsg::Kill).unwrap();
    }

    #[tokio::test]
    async fn two_turns_use_resume_on_second_call() {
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
        let w = engine
            .create_workspace(p.id, "cx", "helm/cx", "main")
            .await
            .unwrap();
        let s = engine
            .create_session(w.id, "codex", AdapterMode::Structured)
            .unwrap();
        let script = write_fake_codex(dir.path());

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

        tx.send(AdapterMsg::Write("first prompt".into())).unwrap();
        let events = wait_for(&engine, s.id, |evs| {
            evs.iter().any(|e| matches!(&e.event, SessionEvent::Message { text, .. } if text == "codex says hi"))
        })
        .await;
        assert!(events
            .iter()
            .any(|e| matches!(&e.event, SessionEvent::Cost { model, .. } if model == "codex")));

        // wait until back to WaitingForInput, then send turn 2
        wait_for(&engine, s.id, |evs| {
            evs.iter()
                .filter(|e| {
                    matches!(
                        &e.event,
                        SessionEvent::Status {
                            state: SessionState::WaitingForInput
                        }
                    )
                })
                .count()
                >= 2
        })
        .await;
        tx.send(AdapterMsg::Write("second prompt".into())).unwrap();
        wait_for(&engine, s.id, |evs| {
            evs.iter()
                .filter(|e| {
                    matches!(
                        &e.event,
                        SessionEvent::Status {
                            state: SessionState::WaitingForInput
                        }
                    )
                })
                .count()
                >= 3
        })
        .await;

        let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0].starts_with("exec --json"),
            "first call: {}",
            lines[0]
        );
        assert!(lines[0].contains("first prompt"));
        assert!(
            lines[1].starts_with("exec resume thread-fake-9 --json"),
            "second call: {}",
            lines[1]
        );
        assert!(lines[1].contains("second prompt"));

        let session = engine.list_sessions(w.id).unwrap().remove(0);
        assert_eq!(session.resume_token.as_deref(), Some("thread-fake-9"));

        tx.send(AdapterMsg::Kill).unwrap();
        let ok = tokio::task::spawn_blocking(move || done_rx.recv_timeout(Duration::from_secs(10)))
            .await
            .unwrap()
            .expect("on_exit called");
        assert!(ok, "idle kill is a clean end");
    }

    /// Dropping the sender WHILE A TURN IS IN FLIGHT must terminate the task and
    /// fire `on_exit` exactly once — without busy-spinning the inner turn loop.
    /// The child sleeps so the turn is genuinely in-flight when we drop `tx`;
    /// the `None` recv arm must kill once, stop polling, drain to EOF, and exit.
    #[tokio::test]
    async fn dropped_sender_mid_turn_fires_on_exit() {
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
        let w = engine
            .create_workspace(p.id, "cx", "helm/cx", "main")
            .await
            .unwrap();
        let s = engine
            .create_session(w.id, "codex", AdapterMode::Structured)
            .unwrap();
        let script = write_slow_fake_codex(dir.path());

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

        tx.send(AdapterMsg::Write("in-flight prompt".into()))
            .unwrap();

        // Wait until the turn is running (child spawned) before dropping.
        wait_for(&engine, s.id, |evs| {
            evs.iter().any(|e| {
                matches!(
                    &e.event,
                    SessionEvent::Status {
                        state: SessionState::Running
                    }
                )
            })
        })
        .await;

        // Close the channel mid-turn: hits the `None` recv arm in the turn loop.
        drop(tx);

        let ok = tokio::task::spawn_blocking(move || done_rx.recv_timeout(Duration::from_secs(10)))
            .await
            .unwrap()
            .expect("on_exit called after mid-turn channel close");
        assert!(ok, "channel close is a clean end");
    }

    /// Interrupting a codex turn kills only that turn's child: the transcript
    /// records "turn interrupted", the session returns to WaitingForInput, and
    /// on_exit is NOT called (the session stays alive for the next turn).
    #[tokio::test]
    async fn interrupt_mid_turn_records_message_and_keeps_session_alive() {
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
        let w = engine
            .create_workspace(p.id, "cx", "helm/cx", "main")
            .await
            .unwrap();
        let s = engine
            .create_session(w.id, "codex", AdapterMode::Structured)
            .unwrap();
        let script = write_slow_fake_codex(dir.path());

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

        tx.send(AdapterMsg::Write("in-flight prompt".into()))
            .unwrap();

        // Wait until the turn is running (child spawned) before interrupting.
        wait_for(&engine, s.id, |evs| {
            evs.iter().any(|e| {
                matches!(
                    &e.event,
                    SessionEvent::Status {
                        state: SessionState::Running
                    }
                )
            })
        })
        .await;

        // Interrupt kills the turn's child; the session must survive.
        tx.send(AdapterMsg::Interrupt).unwrap();

        // Transcript records the abort and returns to WaitingForInput.
        wait_for(&engine, s.id, |evs| {
            evs.iter().any(|e| matches!(&e.event, SessionEvent::Message { role, text } if role == "system" && text == "turn interrupted"))
        })
        .await;
        wait_for(&engine, s.id, |evs| {
            evs.iter()
                .filter(|e| {
                    matches!(
                        &e.event,
                        SessionEvent::Status {
                            state: SessionState::WaitingForInput
                        }
                    )
                })
                .count()
                >= 2
        })
        .await;

        // on_exit must NOT have fired: the session is still alive.
        assert!(
            done_rx.try_recv().is_err(),
            "on_exit must not be called for an interrupted-but-live session"
        );

        // Confirm the session accepts a follow-up: Kill ends it cleanly via on_exit.
        tx.send(AdapterMsg::Kill).unwrap();
        let ok = tokio::task::spawn_blocking(move || done_rx.recv_timeout(Duration::from_secs(10)))
            .await
            .unwrap()
            .expect("on_exit called after Kill");
        assert!(ok, "kill after interrupt is a clean end");
    }
}
