use helm_protocol::{RpcRequest, ServerMessage};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, Mutex};

/// Pending-request registry: correlates a response `id` to the waiting caller.
type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

/// ndjson RPC client for helmd. `call` resolves by id; server pushes
/// (EventPush lines without an id) arrive on the returned mpsc receiver.
#[derive(Clone)]
pub struct DaemonClient {
    next_id: Arc<AtomicU64>,
    pending: PendingMap,
    writer: mpsc::UnboundedSender<String>,
    /// Set true by the reader task when the connection drops, so late `call`s
    /// fail fast instead of parking a oneshot that will never be answered.
    closed: Arc<AtomicBool>,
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
                if write_half
                    .write_all(format!("{line}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let (push_tx, push_rx) = mpsc::unbounded_channel::<Value>();
        let closed = Arc::new(AtomicBool::new(false));

        let pending_reader = pending.clone();
        let closed_reader = closed.clone();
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
                        let _ =
                            push_tx.send(serde_json::to_value(push.event).unwrap_or(Value::Null));
                    }
                    Err(_) => {} // tolerate garbage
                }
            }
            // connection closed: mark closed BEFORE draining so any `call` that
            // inserts after the drain observes `closed` on its re-check and bails
            // out instead of parking a oneshot that will never be answered.
            closed_reader.store(true, Ordering::SeqCst);
            for (_, tx) in pending_reader.lock().await.drain() {
                let _ = tx.send(Err("daemon connection lost".into()));
            }
        });

        Ok((
            DaemonClient {
                next_id: Arc::new(AtomicU64::new(1)),
                pending,
                writer: writer_tx,
                closed,
            },
            push_rx,
        ))
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("daemon connection lost".into());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        // Re-check after inserting: the reader could have closed between the
        // check above and this insert. Remove our own entry and bail if so.
        if self.closed.load(Ordering::SeqCst) {
            self.pending.lock().await.remove(&id);
            return Err("daemon connection lost".into());
        }
        let req = RpcRequest {
            id,
            method: method.into(),
            params,
        };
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    /// Stub daemon: answers ping/version, echoes params for "echo",
    /// and pushes one canned event after answering "events.subscribe".
    async fn stub_daemon(listener: UnixListener) {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                    let id = req["id"].as_u64().unwrap();
                    let resp = match req["method"].as_str().unwrap() {
                        "version" => {
                            serde_json::json!({"id": id, "result": {"version": "stub"}, "error": null})
                        }
                        "echo" => {
                            serde_json::json!({"id": id, "result": req["params"], "error": null})
                        }
                        "events.subscribe" => {
                            serde_json::json!({"id": id, "result": {"subscribed": true}, "error": null})
                        }
                        _ => {
                            serde_json::json!({"id": id, "result": null, "error": {"code": -32601, "message": "unknown"}})
                        }
                    };
                    write
                        .write_all(format!("{resp}\n").as_bytes())
                        .await
                        .unwrap();
                    if req["method"] == "events.subscribe" {
                        let push = serde_json::json!({"event": {"session_id": 1, "seq": 1, "event": {"type": "status", "state": "running"}}});
                        write
                            .write_all(format!("{push}\n").as_bytes())
                            .await
                            .unwrap();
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
        let v = client
            .call("version", serde_json::Value::Null)
            .await
            .unwrap();
        assert_eq!(v["version"], "stub");
        let echoed = client
            .call("echo", serde_json::json!({"x": 1}))
            .await
            .unwrap();
        assert_eq!(echoed["x"], 1);
        let err = client
            .call("nope", serde_json::Value::Null)
            .await
            .unwrap_err();
        assert!(err.contains("unknown"));

        // subscribe: response resolves AND the push arrives on the push channel
        let sub = client
            .call("events.subscribe", serde_json::Value::Null)
            .await
            .unwrap();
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

    /// Answers exactly one request, then shuts down its write side (client
    /// reader hits EOF) while keeping its read side open (client writer stays
    /// alive) — the exact shape that could orphan a late `call`.
    async fn stub_reader_dies(listener: UnixListener) {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        if let Ok(Some(line)) = lines.next_line().await {
            let req: serde_json::Value = serde_json::from_str(&line).unwrap();
            let id = req["id"].as_u64().unwrap();
            let resp = serde_json::json!({"id": id, "result": {"ok": true}, "error": null});
            write
                .write_all(format!("{resp}\n").as_bytes())
                .await
                .unwrap();
        }
        write.shutdown().await.unwrap();
        // Keep draining so the client's writer never sees a broken pipe.
        while let Ok(Some(_)) = lines.next_line().await {}
    }

    #[tokio::test]
    async fn call_after_connection_close_errors_instead_of_hanging() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("helmd.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(stub_reader_dies(listener));
        let (client, _pushes) = DaemonClient::connect(&sock).await.unwrap();

        // First call succeeds; the server then shuts its write side.
        let first = client.call("version", Value::Null).await.unwrap();
        assert_eq!(first["ok"], true);

        // Wait for the reader task to observe EOF and mark the client closed.
        loop {
            if client.call("echo", Value::Null).await.is_err() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        // A further call — inserted after the reader drained — must fail fast,
        // not hang forever on an orphaned oneshot.
        let late = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            client.call("echo", Value::Null),
        )
        .await
        .expect("call hung after connection close");
        assert_eq!(late.unwrap_err(), "daemon connection lost");
    }
}
