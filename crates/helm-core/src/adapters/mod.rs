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
}
