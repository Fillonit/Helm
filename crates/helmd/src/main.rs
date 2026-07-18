use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{signal, SignalKind};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let data_dir = std::env::var("HELM_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs::home_dir().expect("no home directory").join(".helm"));
    std::fs::create_dir_all(&data_dir)?;
    let sock_path = data_dir.join("helmd.sock");

    // Detect a live daemon; clean up a stale socket.
    if sock_path.exists() {
        if ping(&sock_path).await {
            anyhow::bail!("helmd already running at {}", sock_path.display());
        }
        std::fs::remove_file(&sock_path)?;
    }

    let config = helm_core::HelmConfig::load(&data_dir.join("config.toml"))?;
    let engine = Arc::new(helm_core::Engine::new(
        &data_dir.join("helm.db"),
        data_dir.join("worktrees"),
        config,
    )?);
    let listener = UnixListener::bind(&sock_path)?;
    eprintln!(
        "helmd {} listening on {}",
        env!("CARGO_PKG_VERSION"),
        sock_path.display()
    );

    let mut sigterm = signal(SignalKind::terminate())?;
    let outcome = tokio::select! {
        result = helmd::server::serve(engine, listener) => result,
        _ = tokio::signal::ctrl_c() => {
            eprintln!("helmd: shutting down");
            Ok(())
        }
        _ = sigterm.recv() => {
            eprintln!("helmd: shutting down (SIGTERM)");
            Ok(())
        }
    };
    let _ = std::fs::remove_file(&sock_path);
    outcome
}

async fn ping(sock_path: &std::path::Path) -> bool {
    let Ok(stream) = UnixStream::connect(sock_path).await else {
        return false;
    };
    let mut reader = BufReader::new(stream);
    if reader
        .get_mut()
        .write_all(b"{\"id\":0,\"method\":\"ping\"}\n")
        .await
        .is_err()
    {
        return false;
    }
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        reader.read_line(&mut line),
    )
    .await
    .map(|r| r.is_ok() && line.contains("pong"))
    .unwrap_or(false)
}
