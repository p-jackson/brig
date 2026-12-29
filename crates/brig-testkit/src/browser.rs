use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::{env, io};

use anyhow::{Result, bail};

use crate::program::built_program;

const PROGRAM: &str = "browser-stand-in";

pub fn browser_command(opened: &Path) -> Result<String> {
    let program = built_program("brig-testkit", PROGRAM)?;
    Ok(serde_json::to_string(&[program.as_path(), opened])?)
}

pub fn opened_addresses(opened: &Path) -> io::Result<Vec<String>> {
    match fs::read_to_string(opened) {
        Ok(text) => Ok(text.lines().map(Into::into).collect()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

pub fn stand_in_for_browser() -> Result<()> {
    let arguments: Vec<_> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [opened, address] = arguments.as_slice() else {
        bail!("usage: {PROGRAM} <file> <address>");
    };
    let mut opened = OpenOptions::new().create(true).append(true).open(opened)?;
    writeln!(opened, "{}", address.display())?;
    Ok(())
}
