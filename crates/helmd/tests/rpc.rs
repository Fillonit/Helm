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
    let engine = helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt")).unwrap();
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
            "project_id": project_id, "name": "feat-y"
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
    let engine =
        Arc::new(helm_core::Engine::new(&dir.path().join("db"), dir.path().join("wt")).unwrap());
    let sock = dir.path().join("helmd.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    tokio::spawn(helmd::server::serve(engine.clone(), listener));

    let p = engine
        .create_project("demo", &repo.path().to_string_lossy(), "main", None)
        .unwrap();
    let w = engine.create_workspace(p.id, "sub").await.unwrap();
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
