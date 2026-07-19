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

    // Signalled once the read loop ends so any live-forwarder tasks spawned for
    // this connection stop waiting on the broadcast bus and release their
    // `out_tx` clones promptly, letting the writer task observe channel-closed.
    let shutdown = std::sync::Arc::new(tokio::sync::Notify::new());

    // NOTE (Phase 2 decision): out_tx is deliberately unbounded. helmd serves a
    // single local client; a bounded channel + drop/re-sync policy is deferred
    // until remote clients exist. Revisit before any networked transport.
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
                if req.method == "events.subscribe" {
                    // Special-cased so the outbound order is guaranteed:
                    // response first, then backlog pushes, then live pushes.
                    subscribe_and_respond(engine.clone(), out_tx.clone(), &req, shutdown.clone());
                    continue;
                }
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
    shutdown.notify_waiters();
    drop(out_tx);
    let _ = writer.await;
    Ok(())
}

fn subscribe_and_respond(
    engine: Arc<Engine>,
    out_tx: mpsc::UnboundedSender<String>,
    req: &RpcRequest,
    shutdown: std::sync::Arc<tokio::sync::Notify>,
) {
    let send_error = |err: RpcError| {
        let resp = RpcResponse {
            id: req.id,
            result: None,
            error: Some(err),
        };
        let _ = out_tx.send(serde_json::to_string(&resp).unwrap());
    };

    // A present-but-malformed param is rejected rather than silently coerced
    // (a bad `session_id` would otherwise become an UNFILTERED subscription).
    let session_filter = match optional_field_i64(&req.params, "session_id") {
        Ok(v) => v,
        Err(err) => return send_error(err),
    };
    let after_seq = match optional_field_i64(&req.params, "after_seq") {
        Ok(v) => v.unwrap_or(0),
        Err(err) => return send_error(err),
    };

    // Subscribe BEFORE reading the backlog so no event falls in the gap;
    // seq dedupe below handles any overlap.
    let mut rx = engine.subscribe();

    let backlog = match session_filter {
        Some(sid) => match engine.events_since(sid, after_seq) {
            Ok(events) => events,
            Err(e) => return send_error(engine_err(e)),
        },
        None => Vec::new(),
    };

    // 1. Response line.
    let resp = RpcResponse {
        id: req.id,
        result: Some(json!({ "subscribed": true })),
        error: None,
    };
    let _ = out_tx.send(serde_json::to_string(&resp).unwrap());
    // 2. Backlog pushes.
    let mut last_seq: i64 = backlog.last().map(|e| e.seq).unwrap_or(after_seq);
    for env in &backlog {
        let _ = push(&out_tx, env);
    }
    // 3. Live pushes.
    tokio::spawn(async move {
        // Create the Notified future ONCE, outside the loop, and pin it.
        // Recreating it per iteration races against `notify_waiters`: a
        // notification that fired between iterations would be missed.
        let notified = shutdown.notified();
        tokio::pin!(notified);
        loop {
            let recv = tokio::select! {
                r = rx.recv() => r,
                _ = &mut notified => break, // connection closed — exit promptly
            };
            match recv {
                Ok(env) => {
                    if let Some(sid) = session_filter {
                        if env.session_id != sid || env.seq <= last_seq {
                            continue;
                        }
                        last_seq = env.seq;
                    }
                    if push(&out_tx, &env).is_err() {
                        break; // client gone
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    if let Some(sid) = session_filter {
                        if let Ok(missed) = engine.events_since(sid, last_seq) {
                            for env in missed {
                                last_seq = env.seq;
                                if push(&out_tx, &env).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
        // NOTE: if notify_waiters fires before this future's first poll, the
        // wakeup can be missed — the old exit path (push send fails on the
        // next event) remains as the fallback, so worst case degrades to the
        // pre-fix behavior instead of leaking forever.
    });
}

fn push(out_tx: &mpsc::UnboundedSender<String>, env: &EventEnvelope) -> Result<(), ()> {
    let msg = serde_json::to_string(&EventPush { event: env.clone() }).map_err(|_| ())?;
    out_tx.send(msg).map_err(|_| ())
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

/// Optional integer param: an absent (or null) field yields `None`, but a field
/// that is present with a non-integer value is an error rather than a silent
/// coercion to the default.
fn optional_field_i64(params: &Value, key: &str) -> Result<Option<i64>, RpcError> {
    match &params[key] {
        Value::Null => Ok(None),
        v => v
            .as_i64()
            .map(Some)
            .ok_or_else(|| bad_params(&format!("field `{key}` must be an integer"))),
    }
}

/// Optional string param: an absent (or null) field yields `None`, but a field
/// that is present with a non-string value is an error rather than a silent
/// coercion to the default.
fn optional_field_str(params: &Value, key: &str) -> Result<Option<String>, RpcError> {
    match &params[key] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        _ => Err(bad_params(&format!("`{key}` must be a string"))),
    }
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
        "project.update" => {
            let project = engine
                .update_project(
                    field_i64(p, "project_id")?,
                    field_str(p, "name")?,
                    field_str(p, "base_branch")?,
                    p["setup_script"].as_str(),
                )
                .map_err(engine_err)?;
            Ok(serde_json::to_value(project).unwrap())
        }
        "project.delete" => {
            engine
                .delete_project(field_i64(p, "project_id")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "project.list" => {
            Ok(serde_json::to_value(engine.list_projects().map_err(engine_err)?).unwrap())
        }
        "workspace.create" => {
            let branch = field_str(p, "branch")?;
            let base_branch = field_str(p, "base_branch")?;
            // `name` is optional: fall back to the branch's last path segment
            // (e.g. `helm/fix-login` -> `fix-login`) when the caller omits it.
            let name = optional_field_str(p, "name")?
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| branch.rsplit('/').next().unwrap_or(branch).to_string());
            let workspace = engine
                .create_workspace(field_i64(p, "project_id")?, &name, branch, base_branch)
                .await
                .map_err(engine_err)?;
            Ok(serde_json::to_value(workspace).unwrap())
        }
        "workspace.branches" => {
            let branches = engine
                .list_branches(field_i64(p, "project_id")?)
                .await
                .map_err(engine_err)?;
            Ok(serde_json::to_value(branches).unwrap())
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
        "workspace.commands" => {
            let commands = engine
                .list_commands(field_i64(p, "workspace_id")?)
                .map_err(engine_err)?;
            Ok(serde_json::to_value(commands).unwrap())
        }
        "workspace.changed_files" => {
            let files = engine
                .workspace_changed_files(field_i64(p, "workspace_id")?)
                .await
                .map_err(engine_err)?;
            Ok(serde_json::to_value(files).unwrap())
        }
        "workspace.file_diff" => {
            let diff = engine
                .file_diff(field_i64(p, "workspace_id")?, field_str(p, "path")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::String(diff))
        }
        "workspace.read_file" => {
            let content = engine
                .read_file(field_i64(p, "workspace_id")?, field_str(p, "path")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::String(content))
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
            let after_seq = optional_field_i64(p, "after_seq")?.unwrap_or(0);
            let events = engine
                .events_since(field_i64(p, "session_id")?, after_seq)
                .map_err(engine_err)?;
            Ok(serde_json::to_value(events).unwrap())
        }
        "session.start" => {
            let model = optional_field_str(p, "model")?;
            let effort = optional_field_str(p, "effort")?;
            let session = engine
                .start_session(
                    field_i64(p, "workspace_id")?,
                    field_str(p, "agent")?,
                    model,
                    effort,
                )
                .await
                .map_err(engine_err)?;
            Ok(serde_json::to_value(session).unwrap())
        }
        "agent.options" => {
            let opts = engine.agent_options(field_str(p, "agent")?);
            Ok(serde_json::to_value(opts).unwrap())
        }
        "session.set_model" => {
            let model = optional_field_str(p, "model")?;
            let effort = optional_field_str(p, "effort")?;
            engine
                .set_session_model_effort(field_i64(p, "session_id")?, model, effort)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "session.send" => {
            engine
                .send_to_session(field_i64(p, "session_id")?, field_str(p, "text")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "session.interrupt" => {
            engine
                .interrupt_session(field_i64(p, "session_id")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "session.delete" => {
            engine
                .delete_session(field_i64(p, "session_id")?)
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "session.resize" => {
            let cols = field_i64(p, "cols")?.clamp(1, 1000) as u16;
            let rows = field_i64(p, "rows")?.clamp(1, 1000) as u16;
            engine
                .resize_session(field_i64(p, "session_id")?, cols, rows)
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "checkpoint.list" => {
            let list = engine
                .checkpoints(field_i64(p, "workspace_id")?)
                .await
                .map_err(engine_err)?;
            Ok(serde_json::to_value(list).unwrap())
        }
        "checkpoint.restore" => {
            engine
                .restore_checkpoint(field_i64(p, "checkpoint_id")?)
                .await
                .map_err(engine_err)?;
            Ok(Value::Null)
        }
        "usage.summary" => {
            let wid = optional_field_i64(p, "workspace_id")?;
            let summary = engine.usage(wid).await.map_err(engine_err)?;
            Ok(serde_json::to_value(summary).unwrap())
        }
        // events.subscribe is handled in handle_connection (Task 12), never here.
        _ => Err(RpcError {
            code: ERR_METHOD_NOT_FOUND,
            message: format!("unknown method `{}`", req.method),
        }),
    }
}
