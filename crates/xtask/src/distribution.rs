use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use crate::board;
use crate::process::{build_release, cargo, run};
use crate::tools::Tools;
use crate::worker_program;

const PREPARED: &str = "target/embed";

pub fn build(root: &Path, tools: &Tools) -> Result<PathBuf> {
    let prepared = root.join(PREPARED);
    clear(&prepared)?;
    let worker = worker_program::build(root)?;
    let programs = prepared.join("kits/brig-worker/bin");
    fs::create_dir_all(&programs)?;
    fs::copy(worker, programs.join("brig-worker"))?;
    board::bundle_release_assets_into(tools, &prepared.join("assets"))?;
    let built = build_release(cargo(root).env("BRIG_EMBED", prepared), "brig")?;
    eprintln!("built {}", built.display());
    Ok(built)
}

pub fn install(root: &Path, tools: &Tools) -> Result<()> {
    let home = env::home_dir().context("there is no home directory: set HOME")?;
    let built = build(root, tools)?;
    let installed = put_into(&home.join(".local/bin"), &built)?;
    eprintln!("installed {}", installed.display());
    run(Command::new(installed).args(["skill", "install"]))
}

fn put_into(directory: &Path, built: &Path) -> Result<PathBuf> {
    fs::create_dir_all(directory)
        .with_context(|| format!("could not make {}", directory.display()))?;
    let installed = directory.join("brig");
    let unfinished = directory.join(".brig-unfinished");
    fs::copy(built, &unfinished)
        .and_then(|_| fs::rename(&unfinished, &installed))
        .with_context(|| format!("could not write {}", installed.display()))?;
    Ok(installed)
}

fn clear(directory: &Path) -> Result<()> {
    match fs::remove_dir_all(directory) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("could not clear {}", directory.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;

    use super::*;

    #[test]
    fn a_program_that_is_running_can_be_replaced() {
        let home = tempfile::tempdir().unwrap();
        let directory = home.path().join(".local/bin");
        let sleep = env::split_paths(&env::var_os("PATH").unwrap())
            .map(|directory| directory.join("sleep"))
            .find(|program| program.is_file())
            .unwrap();
        let installed = put_into(&directory, &sleep).unwrap();
        let mode = fs::metadata(&installed).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111);
        let copied_by_another_process = home.path().join("sleep");
        run(Command::new("cp")
            .arg(&sleep)
            .arg(&copied_by_another_process))
        .unwrap();
        fs::rename(copied_by_another_process, &installed).unwrap();
        let mut running = Command::new(&installed)
            .arg("60")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let other = home.path().join("other");
        fs::write(&other, "another program").unwrap();
        let replaced = put_into(&directory, &other);
        running.kill().unwrap();
        running.wait().unwrap();
        replaced.unwrap();
        assert_eq!(fs::read(&installed).unwrap(), b"another program");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
    }
}
