use std::fmt;

/// An error the TUI shows in its panel, such as invalid input or a failed jj or tmux command. Any
/// other error exits.
#[derive(Debug)]
pub struct UserError(pub String);

impl UserError {
    pub fn session_running(name: &str) -> Self {
        Self(format!("Session '{name}' is already running."))
    }
}

impl fmt::Display for UserError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UserError {}
