use anyhow::{Context, Result, bail};
use std::process::Command;

/// Runs a non-interactive command with its output captured, and returns its stdout, or an error
/// containing its stderr when it fails.
pub fn run_captured(command: &mut Command) -> Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command
        .output()
        .with_context(|| format!("failed to run {program}"))?;
    if !output.status.success() {
        bail!(
            "{program}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    String::from_utf8(output.stdout).with_context(|| format!("{program} printed invalid UTF-8"))
}
