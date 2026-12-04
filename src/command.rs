use crate::error::UserError;
use anyhow::{Context, Result, bail};
use std::process::{Command, Output};

pub fn run_captured(command: &mut Command) -> Result<String> {
    let output = output(command)?;
    if !output.status.success() {
        bail!(UserError(format!(
            "{}: {}",
            program(command),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    String::from_utf8(output.stdout)
        .with_context(|| format!("{} printed invalid UTF-8", program(command)))
}

/// Runs `command` whatever its exit status. Failing to start it is a setup problem, so it exits
/// the TUI.
pub fn output(command: &mut Command) -> Result<Output> {
    command
        .output()
        .with_context(|| format!("failed to run {}", program(command)))
}

fn program(command: &Command) -> String {
    command.get_program().to_string_lossy().into_owned()
}
