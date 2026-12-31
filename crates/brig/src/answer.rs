use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::process;
use tokio::time::timeout;

pub async fn answer_apart(mut command: Command, limit: Duration) -> Result<String> {
    command.stdin(Stdio::null()).process_group(0);
    let mut command = process::Command::from(command);
    let Ok(output) = timeout(limit, command.kill_on_drop(true).output()).await else {
        bail!(
            "{} did not end within {} seconds",
            called(command.as_std()),
            limit.as_secs()
        )
    };
    let output = output.with_context(|| {
        let program = command.as_std().get_program();
        format!("could not start `{}`", program.display())
    })?;
    checked(command.as_std(), &output)?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn checked(command: &Command, output: &Output) -> Result<()> {
    if output.status.success() {
        return Ok(());
    }
    let called = called(command);
    let said = [&output.stderr, &output.stdout]
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let status = output.status;
    if said.is_empty() {
        bail!("{called} ended with {status}")
    }
    bail!("{called} ended with {status}: {said}")
}

fn called(command: &Command) -> String {
    let program = command.get_program().display();
    let word = command.get_args().next().unwrap_or_default().display();
    format!("`{program} {word}`")
}
