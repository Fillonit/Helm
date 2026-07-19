use helm_protocol::{RpcRequest, RpcResponse};
use std::process::Command;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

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

async fn start_server(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let engine = helm_core::Engine::new(
        &dir.path().join("db"),
        dir.path().join("wt"),
        helm_core::HelmConfig::default(),
    )
    .unwrap();
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(Arc::new(engine), listener));
    sock
}

async fn call(
    stream: &mut BufReader<UnixStream>,
    id: u64,
    method: &str,
    params: serde_json::Value,
) -> RpcResponse {
    let req = serde_json::to_string(&RpcRequest {
        id,
        method: method.into(),
        params,
    })
    .unwrap();
    stream
        .get_mut()
        .write_all(format!("{req}\n").as_bytes())
        .await
        .unwrap();
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    serde_json::from_str(&line).unwrap()
}

#[tokio::test]
async fn full_project_workspace_flow_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let sock = start_server(&dir).await;
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let pong = call(&mut c, 1, "ping", serde_json::Value::Null).await;
    assert_eq!(pong.result.unwrap(), serde_json::json!("pong"));

    let p = call(
        &mut c,
        2,
        "project.create",
        serde_json::json!({
            "name": "demo", "repo_path": repo.path().to_string_lossy(), "base_branch": "main"
        }),
    )
    .await;
    let project_id = p.result.unwrap()["id"].as_i64().unwrap();

    let w = call(
        &mut c,
        3,
        "workspace.create",
        serde_json::json!({
            "project_id": project_id, "name": "feat-y", "branch": "helm/feat-y", "base_branch": "main"
        }),
    )
    .await;
    assert_eq!(w.result.as_ref().unwrap()["branch"], "helm/feat-y");

    let unknown = call(&mut c, 4, "nope", serde_json::Value::Null).await;
    assert_eq!(
        unknown.error.unwrap().code,
        helm_protocol::ERR_METHOD_NOT_FOUND
    );
}

#[tokio::test]
async fn changed_files_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let sock = start_server(&dir).await;
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let p = call(
        &mut c,
        1,
        "project.create",
        serde_json::json!({
            "name": "demo", "repo_path": repo.path().to_string_lossy(), "base_branch": "main"
        }),
    )
    .await;
    let pid = p.result.unwrap()["id"].as_i64().unwrap();
    let w = call(
        &mut c,
        2,
        "workspace.create",
        serde_json::json!({"project_id": pid, "name": "changes", "branch": "helm/changes", "base_branch": "main"}),
    )
    .await;
    let wres = w.result.unwrap();
    let wid = wres["id"].as_i64().unwrap();
    let worktree_path = wres["worktree_path"].as_str().unwrap().to_string();

    // Drop an untracked file into the worktree.
    std::fs::write(
        std::path::Path::new(&worktree_path).join("new.txt"),
        "line1\nline2\n",
    )
    .unwrap();

    let changed = call(
        &mut c,
        3,
        "workspace.changed_files",
        serde_json::json!({"workspace_id": wid}),
    )
    .await;
    let arr = changed.result.unwrap();
    let files = arr.as_array().unwrap();
    let entry = files
        .iter()
        .find(|f| f["path"] == "new.txt")
        .expect("new.txt reported");
    assert_eq!(entry["kind"], "untracked");
    assert_eq!(entry["additions"], 2);
    assert_eq!(entry["deletions"], 0);
}

#[tokio::test]
async fn malformed_line_gets_invalid_request_error() {
    let dir = tempfile::tempdir().unwrap();
    let sock = start_server(&dir).await;
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());
    c.get_mut().write_all(b"not json\n").await.unwrap();
    let mut line = String::new();
    c.read_line(&mut line).await.unwrap();
    let resp: RpcResponse = serde_json::from_str(&line).unwrap();
    assert_eq!(resp.error.unwrap().code, helm_protocol::ERR_INVALID_REQUEST);
}

use helm_protocol::ServerMessage;

#[tokio::test]
async fn subscribe_delivers_backlog_then_live_events() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();

    // Build engine directly so we can emit events server-side.
    let engine = Arc::new(
        helm_core::Engine::new(
            &dir.path().join("db"),
            dir.path().join("wt"),
            helm_core::HelmConfig::default(),
        )
        .unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));

    let p = engine
        .create_project("demo", &repo.path().to_string_lossy(), "main", None)
        .unwrap();
    let w = engine
        .create_workspace(p.id, "sub", "helm/sub", "main")
        .await
        .unwrap();
    let s = engine
        .create_session(w.id, "claude-code", helm_protocol::AdapterMode::Structured)
        .unwrap();
    engine
        .emit(
            s.id,
            helm_protocol::SessionEvent::Message {
                role: "user".into(),
                text: "backlog".into(),
            },
        )
        .unwrap();

    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());
    let resp = call(
        &mut c,
        1,
        "events.subscribe",
        serde_json::json!({
            "session_id": s.id, "after_seq": 0
        }),
    )
    .await;
    assert_eq!(resp.result.unwrap()["subscribed"], true);

    // Backlog event arrives first.
    let mut line = String::new();
    c.read_line(&mut line).await.unwrap();
    let ServerMessage::Push(push) = serde_json::from_str::<ServerMessage>(&line).unwrap() else {
        panic!("expected push, got: {line}");
    };
    assert_eq!(push.event.seq, 1);

    // Then a live event.
    engine
        .emit(
            s.id,
            helm_protocol::SessionEvent::Message {
                role: "user".into(),
                text: "live".into(),
            },
        )
        .unwrap();
    line.clear();
    c.read_line(&mut line).await.unwrap();
    let ServerMessage::Push(push) = serde_json::from_str::<ServerMessage>(&line).unwrap() else {
        panic!("expected push, got: {line}");
    };
    assert_eq!(push.event.seq, 2);
}

/// Read the next line and assert it is an event push, returning its seq.
async fn read_push_seq(c: &mut BufReader<UnixStream>) -> i64 {
    let mut line = String::new();
    c.read_line(&mut line).await.unwrap();
    match serde_json::from_str::<ServerMessage>(&line).unwrap() {
        ServerMessage::Push(push) => push.event.seq,
        ServerMessage::Response(resp) => panic!("expected push, got response: {resp:?}"),
    }
}

#[tokio::test]
async fn session_events_rejects_non_integer_after_seq() {
    let dir = tempfile::tempdir().unwrap();
    let sock = start_server(&dir).await;
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let resp = call(
        &mut c,
        1,
        "session.events",
        serde_json::json!({ "session_id": 1, "after_seq": "bogus" }),
    )
    .await;
    assert_eq!(resp.error.unwrap().code, helm_protocol::ERR_INVALID_PARAMS);
    assert!(resp.result.is_none());
}

#[tokio::test]
async fn subscribe_rejects_non_integer_session_id() {
    let dir = tempfile::tempdir().unwrap();
    let sock = start_server(&dir).await;
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    // A malformed session_id must be rejected, not silently coerced into an
    // unfiltered subscription. The error is a normal response for the id.
    let resp = call(
        &mut c,
        1,
        "events.subscribe",
        serde_json::json!({ "session_id": "oops", "after_seq": 0 }),
    )
    .await;
    assert_eq!(resp.error.unwrap().code, helm_protocol::ERR_INVALID_PARAMS);
    assert!(resp.result.is_none());
}

#[tokio::test]
async fn subscribe_dedupes_backlog_and_live_across_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(
        helm_core::Engine::new(
            &dir.path().join("db"),
            dir.path().join("wt"),
            helm_core::HelmConfig::default(),
        )
        .unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));

    let p = engine
        .create_project("demo", &repo.path().to_string_lossy(), "main", None)
        .unwrap();
    let w = engine
        .create_workspace(p.id, "sub", "helm/sub", "main")
        .await
        .unwrap();
    let s = engine
        .create_session(w.id, "claude-code", helm_protocol::AdapterMode::Structured)
        .unwrap();

    let emit = |text: &str| {
        engine
            .emit(
                s.id,
                helm_protocol::SessionEvent::Message {
                    role: "user".into(),
                    text: text.into(),
                },
            )
            .unwrap()
    };

    // seq 1 exists before the subscription: it is delivered as backlog.
    emit("one");

    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());
    let resp = call(
        &mut c,
        1,
        "events.subscribe",
        serde_json::json!({ "session_id": s.id, "after_seq": 0 }),
    )
    .await;
    assert_eq!(resp.result.unwrap()["subscribed"], true);

    assert_eq!(read_push_seq(&mut c).await, 1);

    // seq 2 is live. The next push must be 2, never a duplicate of 1 — this
    // pins the `seq <= last_seq` dedupe across the backlog/live boundary.
    emit("two");
    assert_eq!(read_push_seq(&mut c).await, 2);
}

#[tokio::test]
async fn subscribe_catches_up_from_nonzero_after_seq() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(
        helm_core::Engine::new(
            &dir.path().join("db"),
            dir.path().join("wt"),
            helm_core::HelmConfig::default(),
        )
        .unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));

    let p = engine
        .create_project("demo", &repo.path().to_string_lossy(), "main", None)
        .unwrap();
    let w = engine
        .create_workspace(p.id, "sub", "helm/sub", "main")
        .await
        .unwrap();
    let s = engine
        .create_session(w.id, "claude-code", helm_protocol::AdapterMode::Structured)
        .unwrap();

    let emit = |text: &str| {
        engine
            .emit(
                s.id,
                helm_protocol::SessionEvent::Message {
                    role: "user".into(),
                    text: text.into(),
                },
            )
            .unwrap()
    };

    // Events 1..=3 exist before the subscription.
    emit("one");
    emit("two");
    emit("three");

    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());
    let resp = call(
        &mut c,
        1,
        "events.subscribe",
        serde_json::json!({ "session_id": s.id, "after_seq": 2 }),
    )
    .await;
    assert_eq!(resp.result.unwrap()["subscribed"], true);

    // Only seq 3 is backlog (events_since filtering), and last_seq is seeded
    // from after_seq=2 — the same path the lag re-sync uses.
    assert_eq!(read_push_seq(&mut c).await, 3);

    // A live emit of seq 4 arrives next.
    emit("four");
    assert_eq!(read_push_seq(&mut c).await, 4);
}

#[tokio::test]
async fn abrupt_disconnect_of_subscriber_does_not_wedge_server() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(
        helm_core::Engine::new(
            &dir.path().join("db"),
            dir.path().join("wt"),
            helm_core::HelmConfig::default(),
        )
        .unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));

    let p = engine
        .create_project("demo", &repo.path().to_string_lossy(), "main", None)
        .unwrap();
    let w = engine
        .create_workspace(p.id, "leak", "helm/leak", "main")
        .await
        .unwrap();
    let s = engine
        .create_session(w.id, "x", helm_protocol::AdapterMode::Pty)
        .unwrap();

    // Subscribe, then drop the connection without reading anything more.
    {
        let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());
        let resp = call(
            &mut c,
            1,
            "events.subscribe",
            serde_json::json!({"session_id": s.id, "after_seq": 0}),
        )
        .await;
        assert_eq!(resp.result.unwrap()["subscribed"], true);
    } // dropped here

    // Give the server a beat to notice, then emit with NO subscribers reading.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    engine
        .emit(
            s.id,
            helm_protocol::SessionEvent::Message {
                role: "user".into(),
                text: "after".into(),
            },
        )
        .unwrap();

    // Server must still serve fresh connections correctly.
    let mut c2 = BufReader::new(UnixStream::connect(&sock).await.unwrap());
    let pong = call(&mut c2, 1, "ping", serde_json::Value::Null).await;
    assert_eq!(pong.result.unwrap(), serde_json::json!("pong"));
    let events = call(
        &mut c2,
        2,
        "session.events",
        serde_json::json!({"session_id": s.id, "after_seq": 0}),
    )
    .await;
    assert_eq!(events.result.unwrap().as_array().unwrap().len(), 1);
}

fn cat_config() -> helm_core::HelmConfig {
    helm_core::HelmConfig {
        agents: vec![helm_core::AgentDef {
            name: "cat".into(),
            command: "cat".into(),
            args: vec![],
            adapter: helm_protocol::AdapterMode::Pty,
            models: vec![],
            efforts: vec![],
            default_model: None,
            default_effort: None,
        }],
    }
}

#[tokio::test]
async fn full_session_lifecycle_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(
        helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt"), cat_config())
            .unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let p = call(
        &mut c,
        1,
        "project.create",
        serde_json::json!({
            "name": "demo", "repo_path": repo.path().to_string_lossy(), "base_branch": "main"
        }),
    )
    .await;
    let pid = p.result.unwrap()["id"].as_i64().unwrap();
    let w = call(
        &mut c,
        2,
        "workspace.create",
        serde_json::json!({"project_id": pid, "name": "s", "branch": "helm/s", "base_branch": "main"}),
    )
    .await;
    let wid = w.result.unwrap()["id"].as_i64().unwrap();

    let s = call(
        &mut c,
        3,
        "session.start",
        serde_json::json!({"workspace_id": wid, "agent": "cat"}),
    )
    .await;
    let sres = s.result.unwrap();
    assert_eq!(sres["agent"], "cat");
    let sid = sres["id"].as_i64().unwrap();

    let sent = call(
        &mut c,
        4,
        "session.send",
        serde_json::json!({"session_id": sid, "text": "over-the-wire\n"}),
    )
    .await;
    assert!(sent.error.is_none());

    // A PTY session's sends are raw terminal input, not agent turns, so no
    // checkpoint is created (that is a structured-agent concern).
    let cps = call(
        &mut c,
        5,
        "checkpoint.list",
        serde_json::json!({"workspace_id": wid}),
    )
    .await;
    assert_eq!(cps.result.unwrap().as_array().unwrap().len(), 0);

    // PTY echo eventually lands in the event log
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let evs = call(
            &mut c,
            6,
            "session.events",
            serde_json::json!({"session_id": sid, "after_seq": 0}),
        )
        .await;
        let arr = evs.result.unwrap();
        let has_output = arr
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event"]["type"] == "pty_output");
        if has_output {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no pty output within 10s"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let intr = call(
        &mut c,
        7,
        "session.interrupt",
        serde_json::json!({"session_id": sid}),
    )
    .await;
    assert!(intr.error.is_none());

    let usage = call(&mut c, 8, "usage.summary", serde_json::json!({})).await;
    assert_eq!(usage.result.unwrap()["input_tokens"], 0);

    let unknown_agent = call(
        &mut c,
        9,
        "session.start",
        serde_json::json!({"workspace_id": wid, "agent": "ghost"}),
    )
    .await;
    assert_eq!(unknown_agent.error.unwrap().code, helm_protocol::ERR_ENGINE);
}

// A structured fake agent: only structured turns create checkpoints.
fn fake_claude_config(dir: &std::path::Path) -> helm_core::HelmConfig {
    let script = dir.join("fake-claude.sh");
    std::fs::write(
        &script,
        r#"#!/bin/sh
echo '{"type":"system","subtype":"init","session_id":"s","model":"m"}'
while read -r _line; do
  echo '{"type":"result","subtype":"success","result":"ok","total_cost_usd":0.001,"usage":{"input_tokens":1,"output_tokens":1},"session_id":"s"}'
done
"#,
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();
    helm_core::HelmConfig {
        agents: vec![helm_core::AgentDef {
            name: "claude".into(),
            command: script.to_string_lossy().to_string(),
            args: vec![],
            adapter: helm_protocol::AdapterMode::Structured,
            models: vec![],
            efforts: vec![],
            default_model: None,
            default_effort: None,
        }],
    }
}

#[tokio::test]
async fn checkpoint_restore_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(
        helm_core::Engine::new(
            &dir.path().join("db"),
            dir.path().join("wt"),
            fake_claude_config(dir.path()),
        )
        .unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let p = engine
        .create_project("demo", &repo.path().to_string_lossy(), "main", None)
        .unwrap();
    let w = engine
        .create_workspace(p.id, "cr", "helm/cr", "main")
        .await
        .unwrap();
    let wt = std::path::PathBuf::from(&w.worktree_path);
    let session = engine
        .start_session(w.id, "claude", None, None)
        .await
        .unwrap();

    std::fs::write(wt.join("f.txt"), "keep me\n").unwrap();
    engine.send_to_session(session.id, "turn").await.unwrap();
    // The structured turn snapshots asynchronously — wait for the checkpoint.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if !engine.checkpoints(w.id).await.unwrap().is_empty() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no checkpoint within 10s"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    std::fs::write(wt.join("f.txt"), "broken\n").unwrap();

    let cps = call(
        &mut c,
        1,
        "checkpoint.list",
        serde_json::json!({"workspace_id": w.id}),
    )
    .await;
    let cp_id = cps.result.unwrap().as_array().unwrap()[0]["id"]
        .as_i64()
        .unwrap();
    let restored = call(
        &mut c,
        2,
        "checkpoint.restore",
        serde_json::json!({"checkpoint_id": cp_id}),
    )
    .await;
    assert!(restored.error.is_none());
    assert_eq!(
        std::fs::read_to_string(wt.join("f.txt")).unwrap(),
        "keep me\n"
    );
}

#[tokio::test]
async fn structured_claude_session_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();

    let script = dir.path().join("fake-claude.sh");
    std::fs::write(&script, r#"#!/bin/sh
echo '{"type":"system","subtype":"init","session_id":"sess-sock-1","model":"claude-fable-5"}'
while read -r _line; do
  echo '{"type":"assistant","message":{"model":"claude-fable-5","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"echo hi"}}],"usage":{"input_tokens":1,"output_tokens":1}}}'
  echo '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"hi","is_error":false}]}}'
  echo '{"type":"assistant","message":{"model":"claude-fable-5","content":[{"type":"text","text":"all done"}],"usage":{"input_tokens":1,"output_tokens":2}}}'
  echo '{"type":"result","subtype":"success","result":"all done","total_cost_usd":0.02,"usage":{"input_tokens":2,"output_tokens":3},"session_id":"sess-sock-1"}'
done
"#).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();

    let config = helm_core::HelmConfig {
        agents: vec![helm_core::AgentDef {
            name: "claude".into(),
            command: script.to_string_lossy().to_string(),
            args: vec![],
            adapter: helm_protocol::AdapterMode::Structured,
            models: vec![],
            efforts: vec![],
            default_model: None,
            default_effort: None,
        }],
    };
    let engine = Arc::new(
        helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt"), config).unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    let p = call(
        &mut c,
        1,
        "project.create",
        serde_json::json!({
            "name": "demo", "repo_path": repo.path().to_string_lossy(), "base_branch": "main"
        }),
    )
    .await;
    let pid = p.result.unwrap()["id"].as_i64().unwrap();
    let w = call(
        &mut c,
        2,
        "workspace.create",
        serde_json::json!({"project_id": pid, "name": "structured", "branch": "helm/structured", "base_branch": "main"}),
    )
    .await;
    let wid = w.result.unwrap()["id"].as_i64().unwrap();
    let s = call(
        &mut c,
        3,
        "session.start",
        serde_json::json!({"workspace_id": wid, "agent": "claude"}),
    )
    .await;
    let sid = s.result.unwrap()["id"].as_i64().unwrap();

    call(
        &mut c,
        4,
        "session.send",
        serde_json::json!({"session_id": sid, "text": "run it"}),
    )
    .await;

    // poll until the full structured turn is in the log
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let events = loop {
        let evs = call(
            &mut c,
            5,
            "session.events",
            serde_json::json!({"session_id": sid, "after_seq": 0}),
        )
        .await;
        let arr = evs.result.unwrap();
        let types: Vec<String> = arr
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["event"]["type"].as_str().unwrap_or("").to_string())
            .collect();
        if types.contains(&"tool_call".to_string())
            && types.contains(&"tool_result".to_string())
            && types.contains(&"cost".to_string())
        {
            break arr;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "structured events not seen; got {types:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    let arr = events.as_array().unwrap();
    assert!(arr
        .iter()
        .any(|e| e["event"]["type"] == "message" && e["event"]["text"] == "all done"));
    assert!(arr
        .iter()
        .any(|e| e["event"]["type"] == "tool_call" && e["event"]["name"] == "Bash"));

    // usage recorded from the Cost event
    let usage = call(
        &mut c,
        6,
        "usage.summary",
        serde_json::json!({"workspace_id": wid}),
    )
    .await;
    let u = usage.result.unwrap();
    assert_eq!(u["input_tokens"], 2);
    assert_eq!(u["output_tokens"], 3);
    assert!((u["cost_usd"].as_f64().unwrap() - 0.02).abs() < 1e-9);
}

#[tokio::test]
async fn agent_options_and_set_model_over_socket() {
    let dir = tempfile::tempdir().unwrap();
    let repo = temp_repo();
    let engine = Arc::new(
        helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt"), cat_config())
            .unwrap(),
    );
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));
    let mut c = BufReader::new(UnixStream::connect(&sock).await.unwrap());

    // agent.options returns curated claude choices
    let opts = call(
        &mut c,
        1,
        "agent.options",
        serde_json::json!({"agent": "claude"}),
    )
    .await;
    let o = opts.result.unwrap();
    assert!(o["models"].as_array().unwrap().iter().any(|m| m == "fable"));
    assert_eq!(o["default_effort"], "high");

    // start a cat (pty) session with explicit model/effort, then change it
    let p = engine
        .create_project("d", &repo.path().to_string_lossy(), "main", None)
        .unwrap();
    let w = engine
        .create_workspace(p.id, "s", "helm/s", "main")
        .await
        .unwrap();
    let s = call(
        &mut c,
        2,
        "session.start",
        serde_json::json!({
            "workspace_id": w.id, "agent": "cat", "model": "m1", "effort": "high"
        }),
    )
    .await;
    let sid = s.result.unwrap()["id"].as_i64().unwrap();

    let set = call(
        &mut c,
        3,
        "session.set_model",
        serde_json::json!({
            "session_id": sid, "model": "m2", "effort": "low"
        }),
    )
    .await;
    assert!(set.error.is_none());

    let sessions = call(
        &mut c,
        4,
        "session.list",
        serde_json::json!({"workspace_id": w.id}),
    )
    .await;
    let list = sessions.result.unwrap();
    let row = &list.as_array().unwrap()[0];
    assert_eq!(row["model"], "m2");
    assert_eq!(row["effort"], "low");

    // bad param type -> -32602
    let bad = call(
        &mut c,
        5,
        "session.start",
        serde_json::json!({
            "workspace_id": w.id, "agent": "cat", "model": 7
        }),
    )
    .await;
    assert_eq!(bad.error.unwrap().code, helm_protocol::ERR_INVALID_PARAMS);
}
