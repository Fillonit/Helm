pub mod claude;
pub mod claude_parser;
pub mod codex;
pub mod codex_parser;
pub mod pty;

/// Control messages a running adapter accepts.
#[derive(Debug)]
pub enum AdapterMsg {
    /// Raw bytes to write to the agent's stdin/PTY.
    Write(String),
    /// Send SIGINT semantics (ctrl-c byte on a PTY).
    Interrupt,
    /// Hard-kill the child process.
    Kill,
    /// Change the model/effort a live structured session uses on its next turn.
    /// `None` means "fall back to the agent default".
    SetModelEffort {
        model: Option<String>,
        effort: Option<String>,
    },
    /// Resize the PTY to match the frontend terminal viewport (cols × rows), so
    /// full-screen TUIs (e.g. Claude Code) render at the right width. Ignored by
    /// structured adapters.
    Resize { cols: u16, rows: u16 },
}
