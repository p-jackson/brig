use std::env;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

const NO_DESKTOP: &str = "unix:path=/dev/null/no-desktop";

pub fn built_program(package: &str, name: &str) -> Result<PathBuf> {
    let beside_the_test = env::current_exe()?
        .ancestors()
        .map(|directory| directory.join(name))
        .find(|program| program.is_file());
    beside_the_test.map_or_else(|| build(package, name), Ok)
}

#[must_use]
pub fn apart_from_the_desktop(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    for (name, _) in env::vars_os() {
        if name.as_bytes().starts_with(b"HERDR_") {
            command.env_remove(name);
        }
    }
    command
        .env("DBUS_SESSION_BUS_ADDRESS", NO_DESKTOP)
        .env("PATH", path_with_no_desktop(None));
    command
}

pub fn path_with_no_desktop(first: Option<&Path>) -> OsString {
    let no_desktop = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-desktop");
    let mut path = OsString::new();
    for directory in first.into_iter().chain([no_desktop.as_path()]) {
        path.push(directory);
        path.push(":");
    }
    path.push(env::var_os("PATH").unwrap_or_default());
    path
}

fn build(package: &str, name: &str) -> Result<PathBuf> {
    let output = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["build", "--quiet", "--locked", "--message-format", "json"])
        .args(["--package", package, "--bin", name])
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("could not start cargo to build {name}"))?;
    ensure!(output.status.success(), "cargo could not build {name}");
    String::from_utf8(output.stdout)?
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|message| message.get("executable")?.as_str().map(PathBuf::from))
        .with_context(|| format!("cargo did not say where it built {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SbxStandIn;

    #[test]
    fn what_raises_a_notification_is_never_the_real_program() {
        let no_desktop = concat!(env!("CARGO_MANIFEST_DIR"), "/no-desktop");
        let with_sbx = SbxStandIn::new().unwrap();
        for name in ["notify-send", "osascript"] {
            for stand_in in [None, Some(&with_sbx)] {
                let mut command = apart_from_the_desktop("/bin/sh");
                command.args(["-c", "command -v \"$0\"", name]);
                if let Some(stand_in) = stand_in {
                    command.envs(stand_in.environment());
                }
                let found = String::from_utf8(command.output().unwrap().stdout).unwrap();
                assert_eq!(found, format!("{no_desktop}/{name}\n"));
            }
        }
    }
}
