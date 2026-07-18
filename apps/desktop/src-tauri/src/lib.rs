mod daemon;

use daemon::DaemonClient;
use serde_json::Value;
use tauri::{Emitter, Manager};
use tokio::sync::RwLock;

struct AppState {
    client: RwLock<Option<DaemonClient>>,
}

#[tauri::command]
async fn rpc(
    state: tauri::State<'_, AppState>,
    method: String,
    params: Value,
) -> Result<Value, String> {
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
        .manage(AppState {
            client: RwLock::new(None),
        })
        .invoke_handler(tauri::generate_handler![rpc, daemon_status])
        .setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(connect_loop(handle));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running helm");
}
