use std::env;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail, ensure};
use brig_coordinator::{Config, Paths};

use crate::program::built_program;

const PROGRAM: &str = "alert-stand-in";

pub fn alert_command(sent: &Path) -> Result<String> {
    let program = built_program("brig-testkit", PROGRAM)?;
    let [program, sent] = [&program, sent].map(|path| path.display().to_string());
    Ok(serde_json::to_string(&[
        program.as_str(),
        &sent,
        "{title}",
        "{body}",
    ])?)
}

pub fn sent_alerts(sent: &Path) -> Result<Vec<Vec<String>>> {
    match fs::read_to_string(sent) {
        Ok(text) => Ok(text
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

pub fn stand_in_for_alert_command() -> Result<()> {
    let mut arguments = env::args_os().skip(1);
    let Some(sent) = arguments.next().map(PathBuf::from) else {
        bail!("usage: {PROGRAM} <file> <argument>...");
    };
    let given: Vec<_> = arguments
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let line = serde_json::to_string(&given)? + "\n";
    let mut sent = OpenOptions::new().create(true).append(true).open(sent)?;
    sent.write_all(line.as_bytes())?;
    Ok(())
}

pub fn refuse_real_alerts(paths: &Paths) -> Result<()> {
    let Ok(config) = Config::read(paths.config_file()) else {
        return Ok(());
    };
    ensure!(
        config.alert_command != Config::default().alert_command,
        "a Coordinator of a test would raise notifications on this desktop: {} needs an \
         `alert_command`",
        paths.config_file().display()
    );
    Ok(())
}
