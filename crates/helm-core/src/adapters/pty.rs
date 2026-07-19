use super::AdapterMsg;
use crate::{CoreError, Engine};
use base64::Engine as _;
use helm_protocol::{SessionEvent, SessionState};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

enum PtyOut {
    Data(Vec<u8>),
    Exited(bool), // success?
}

/// Spawn `command args...` inside a PTY with cwd = worktree.
///
/// Emits Running immediately and PtyOutput chunks. The pump does NOT decide the
/// terminal state itself: when the child exits it invokes `on_exit(success)`
/// exactly once (with `success = false` if any output emit failed), and the
/// caller's closure records the final state and releases the runtime handle.
pub fn spawn(
    engine: Arc<Engine>,
    session_id: i64,
    worktree: PathBuf,
    command: String,
    args: Vec<String>,
    on_exit: Box<dyn FnOnce(bool) + Send>,
) -> Result<mpsc::UnboundedSender<AdapterMsg>, CoreError> {
    let pty = native_pty_system();
    let pair = pty
        .openpty(PtySize {
            rows: 32,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| CoreError::Setup(format!("openpty failed: {e}")))?;

    let mut cmd = CommandBuilder::new(&command);
    cmd.args(&args);
    cmd.cwd(&worktree);
    // Advertise a capable terminal so full-screen TUIs use colors + box drawing.
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| CoreError::Setup(format!("spawn {command} failed: {e}")))?;
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| CoreError::Setup(format!("pty reader: {e}")))?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|e| CoreError::Setup(format!("pty writer: {e}")))?;
    let mut killer = child.clone_killer();
    // The master is shared so the control thread can resize it (SIGWINCH) while
    // the async pump holds it open for the session's lifetime.
    let master: Arc<Mutex<Box<dyn MasterPty + Send>>> = Arc::new(Mutex::new(pair.master));

    engine.emit(
        session_id,
        SessionEvent::Status {
            state: SessionState::Running,
        },
    )?;

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<PtyOut>();
    let (in_tx, mut in_rx) = mpsc::unbounded_channel::<AdapterMsg>();

    // Reader thread: PTY output -> chunks; after EOF, reap the child for its status.
    let out_tx_reader = out_tx.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break, // EOF when child exits and slave closed
                Ok(n) => {
                    if out_tx_reader.send(PtyOut::Data(buf[..n].to_vec())).is_err() {
                        break;
                    }
                }
            }
        }
        let success = child.wait().map(|st| st.success()).unwrap_or(false);
        let _ = out_tx_reader.send(PtyOut::Exited(success));
    });

    // Writer thread: control messages -> PTY writer / killer / resize.
    let master_ctl = master.clone();
    std::thread::spawn(move || {
        while let Some(msg) = in_rx.blocking_recv() {
            match msg {
                AdapterMsg::Write(s) => {
                    if writer
                        .write_all(s.as_bytes())
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
                AdapterMsg::Interrupt => {
                    let _ = writer.write_all(&[0x03]).and_then(|_| writer.flush());
                }
                AdapterMsg::Kill => {
                    let _ = killer.kill();
                }
                AdapterMsg::Resize { cols, rows } => {
                    if let Ok(m) = master_ctl.lock() {
                        let _ = m.resize(PtySize {
                            rows,
                            cols,
                            pixel_width: 0,
                            pixel_height: 0,
                        });
                    }
                }
                AdapterMsg::SetModelEffort { .. } => {}
            }
        }
        // channel closed: keep master alive until here; dropping writer closes our side
    });

    // Async pump: chunks -> events. Holds the master so the PTY stays open.
    let master_pump = master;
    tokio::spawn(async move {
        let _master = master_pump; // keep alive for the duration of the session
        let mut on_exit = Some(on_exit);
        // A failed output emit must not skip terminal delivery: keep draining
        // until `Exited` arrives, just stop emitting further data chunks.
        let mut emit_failed = false;
        while let Some(out) = out_rx.recv().await {
            match out {
                PtyOut::Data(bytes) => {
                    if emit_failed {
                        continue;
                    }
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    if engine
                        .emit(session_id, SessionEvent::PtyOutput { data_base64: b64 })
                        .is_err()
                    {
                        emit_failed = true;
                    }
                }
                PtyOut::Exited(success) => {
                    // Exactly-once terminal delivery on every path. A dropped
                    // output chunk downgrades the outcome to a failure.
                    if let Some(f) = on_exit.take() {
                        f(success && !emit_failed);
                    }
                    break;
                }
            }
        }
    });

    Ok(in_tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;
    use helm_protocol::{AdapterMode, SessionEvent, SessionState};
    use std::process::Command;
    use std::sync::Arc;
    use std::time::Duration;

    fn temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let sh = |args: &[&str]| {
            let out = Command::new("git")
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

    async fn setup() -> (
        tempfile::TempDir,
        tempfile::TempDir,
        Arc<Engine>,
        i64,
        std::path::PathBuf,
    ) {
        let repo = temp_repo();
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(
            Engine::new(
                &dir.path().join("db"),
                dir.path().join("wt"),
                crate::HelmConfig::default(),
            )
            .unwrap(),
        );
        let p = engine
            .create_project("p", &repo.path().to_string_lossy(), "main", None)
            .unwrap();
        let w = engine
            .create_workspace(p.id, "pty", "helm/pty", "main")
            .await
            .unwrap();
        let s = engine
            .create_session(w.id, "cat", AdapterMode::Pty)
            .unwrap();
        let wt = std::path::PathBuf::from(&w.worktree_path);
        (repo, dir, engine, s.id, wt)
    }

    /// Mirrors the old pump behavior: record the terminal state from the exit
    /// success flag, so the existing assertions hold unchanged.
    fn on_exit(engine: Arc<Engine>, sid: i64) -> Box<dyn FnOnce(bool) + Send> {
        Box::new(move |success| {
            let state = if success {
                SessionState::Done
            } else {
                SessionState::Errored
            };
            let _ = engine.emit(sid, SessionEvent::Status { state });
            let _ = engine.set_session_state(sid, state);
        })
    }

    fn decoded_output(events: &[helm_protocol::EventEnvelope]) -> String {
        let mut bytes = Vec::new();
        for env in events {
            if let SessionEvent::PtyOutput { data_base64 } = &env.event {
                bytes.extend(
                    base64::engine::general_purpose::STANDARD
                        .decode(data_base64)
                        .unwrap(),
                );
            }
        }
        String::from_utf8_lossy(&bytes).to_string()
    }

    async fn wait_for_state(
        engine: &Engine,
        sid: i64,
        state: SessionState,
    ) -> Vec<helm_protocol::EventEnvelope> {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let events = engine.events_since(sid, 0).unwrap();
                if events
                    .iter()
                    .any(|e| matches!(&e.event, SessionEvent::Status { state: s } if *s == state))
                {
                    return events;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("timed out waiting for session state")
    }

    #[tokio::test]
    async fn cat_echoes_input_and_exits_done_on_eof() {
        let (_r, _d, engine, sid, wt) = setup().await;
        let tx = spawn(
            engine.clone(),
            sid,
            wt,
            "cat".into(),
            vec![],
            on_exit(engine.clone(), sid),
        )
        .unwrap();

        tx.send(AdapterMsg::Write("hello-helm\n".into())).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        tx.send(AdapterMsg::Write("\u{4}".into())).unwrap(); // ctrl-d: EOF

        let events = wait_for_state(&engine, sid, SessionState::Done).await;
        assert!(decoded_output(&events).contains("hello-helm"));
        assert!(events.iter().any(|e| matches!(
            &e.event,
            SessionEvent::Status {
                state: SessionState::Running
            }
        )));
    }

    #[tokio::test]
    async fn nonzero_exit_is_errored() {
        let (_r, _d, engine, sid, wt) = setup().await;
        let _tx = spawn(
            engine.clone(),
            sid,
            wt,
            "sh".into(),
            vec!["-c".into(), "exit 3".into()],
            on_exit(engine.clone(), sid),
        )
        .unwrap();
        wait_for_state(&engine, sid, SessionState::Errored).await;
    }

    #[tokio::test]
    async fn kill_terminates_long_running_child() {
        let (_r, _d, engine, sid, wt) = setup().await;
        let tx = spawn(
            engine.clone(),
            sid,
            wt,
            "sh".into(),
            vec!["-c".into(), "sleep 300".into()],
            on_exit(engine.clone(), sid),
        )
        .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        tx.send(AdapterMsg::Kill).unwrap();
        wait_for_state(&engine, sid, SessionState::Errored).await; // killed => non-zero exit
    }
}
