use helm_core::{CoreError, Engine};
use helm_protocol::*;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

pub async fn serve(engine: Arc<Engine>, listener: UnixListener) -> anyhow::Result<()> {
    loop {
        let (stream, _) = listener.accept().await?;
        let engine = engine.clone();
        tokio::spawn(async move {
            let _ = handle_connection(engine, stream).await;
        });
    }
}

async fn handle_connection(engine: Arc<Engine>, stream: UnixStream) -> anyhow::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    // All outbound lines (responses + event pushes) go through one channel so
    // concurrent writers never interleave partial lines.
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(line) = out_rx.recv().await {
            if write_half
                .write_all(format!("{line}\n").as_bytes())
                .await
                .is_err()
            {
                break;
            }
        }
    });

    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            break; // client disconnected
        }
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<RpcRequest>(&line) {
            Ok(req) => {
                let id = req.id;
                match dispatch(&engine, &req).await {
                    Ok(result) => RpcResponse {
                        id,
                        result: Some(result),
                        error: None,
                    },
                    Err(err) => RpcResponse {
                        id,
                        result: None,
                        error: Some(err),
                    },
                }
            }
            Err(_) => RpcResponse {
                id: 0,
                result: None,
                error: Some(RpcError {
                    code: ERR_INVALID_REQUEST,
                    message: "invalid json".into(),
                }),
            },
        };
        out_tx.send(serde_json::to_string(&response)?)?;
    }
    drop(out_tx);
    let _ = writer.await;
    Ok(())
}

fn engine_err(e: CoreError) -> RpcError {
    RpcError {
        code: ERR_ENGINE,
        message: e.to_string(),
    }
}

fn bad_params(msg: &str) -> RpcError {
    RpcError {
        code: ERR_INVALID_PARAMS,
        message: msg.into(),
    }
}

fn field_i64(params: &Value, key: &str) -> Result<i64, RpcError> {
    params[key]
        .as_i64()
        .ok_or_else(|| bad_params(&format!("missing integer field `{key}`")))
}

fn field_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, RpcError> {
    params[key]
        .as_str()
        .ok_or_else(|| bad_params(&format!("missing string field `{key}`")))
}

async fn dispatch(engine: &Arc<Engine>, req: &RpcRequest) -> Result<Value, RpcError> {
    let p = &req.params;
    match req.method.as_str() {
        "ping" => Ok(json!("pong")),
        "version" => Ok(json!({ "version": env!("CARGO_PKG_VERSION") })),
        "project.create" => {
            let project = engine
                .create_project(
                    field_str(p, "name")?,
                    field_str(p, "repo_path")?,
                    field_str(p, "base_branch")?,
                    p["setup_script"].as_str(),
                )
                .map_err(engine_err)?;
            Ok(serde_json::to_value(project).unwrap())
        }
        "project.list" => {
            Ok(serde_json::to_value(engine.list_projects().map_err(engine_err)?).unwrap())
        }
        "workspace.create" => {
            let workspace = engine
                .create_workspace(field_i64(p, "project_id")?, field_str(p, "name")?)
                .await
                .map_err(engine_err)?;
            Ok(serde_json::to_value(workspace).unwrap())
        }
        "workspace.list" => {
            let list = engine
                .list_workspaces(field_i64(p, "project_id")?)
                .map_err(engine_err)?;
            Ok(serde_json::to_value(list).unwrap())
        }
        "workspace.archive" => {
            engine
                .archive_workspace(field_i64(p, "workspace_id")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "workspace.diff_stat" => {
            let (additions, deletions) = engine
                .workspace_diff_stat(field_i64(p, "workspace_id")?)
                .await
                .map_err(engine_err)?;
            Ok(json!({ "additions": additions, "deletions": deletions }))
        }
        "session.create" => {
            let adapter: AdapterMode = serde_json::from_value(p["adapter"].clone())
                .map_err(|_| bad_params("adapter must be \"structured\" or \"pty\""))?;
            let session = engine
                .create_session(
                    field_i64(p, "workspace_id")?,
                    field_str(p, "agent")?,
                    adapter,
                )
                .map_err(engine_err)?;
            Ok(serde_json::to_value(session).unwrap())
        }
        "session.list" => {
            let list = engine
                .list_sessions(field_i64(p, "workspace_id")?)
                .map_err(engine_err)?;
            Ok(serde_json::to_value(list).unwrap())
        }
        "session.events" => {
            let events = engine
                .events_since(
                    field_i64(p, "session_id")?,
                    p["after_seq"].as_i64().unwrap_or(0),
                )
                .map_err(engine_err)?;
            Ok(serde_json::to_value(events).unwrap())
        }
        // events.subscribe is handled in handle_connection (Task 12), never here.
        _ => Err(RpcError {
            code: ERR_METHOD_NOT_FOUND,
            message: format!("unknown method `{}`", req.method),
        }),
    }
}
