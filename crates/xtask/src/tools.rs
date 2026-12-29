use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Result;

use crate::process::{cargo, run};

const CARGO_DENY: (&str, &str) = ("cargo-deny", "0.22.3");
const CARGO_NEXTEST: (&str, &str) = ("cargo-nextest", "0.9.154");
const SQLX_CLI: (&str, &str) = ("sqlx-cli", "0.9.1");
const TYPOS: (&str, &str) = ("typos-cli", "1.53.0");

pub struct Tools {
    root: PathBuf,
}

impl Tools {
    pub fn install(root: &Path) -> Result<Self> {
        for ((package, version), features) in [
            (CARGO_DENY, &[][..]),
            (CARGO_NEXTEST, &[]),
            (SQLX_CLI, &["--no-default-features", "--features", "sqlite"]),
            (TYPOS, &[]),
        ] {
            run(cargo(root)
                .args(["install", "--quiet", "--locked", "--root", ".tools"])
                .args(["--version", &format!("={version}"), package])
                .args(features)
                .env("CARGO_TARGET_DIR", root.join("target/tools"))
                .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16")
                .env("CARGO_PROFILE_RELEASE_LTO", "off")
                .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "1"))?;
        }
        Ok(Self {
            root: root.to_owned(),
        })
    }

    pub fn cargo_deny(&self) -> Command {
        self.command("cargo-deny")
    }

    pub fn cargo_nextest(&self) -> Command {
        self.command("cargo-nextest")
    }

    pub fn cargo_sqlx(&self) -> Command {
        self.command("cargo-sqlx")
    }

    pub fn typos(&self) -> Command {
        self.command("typos")
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(self.root.join(".tools/bin").join(program));
        command.current_dir(&self.root);
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlx_cli_has_the_version_of_sqlx() {
        let manifest = include_str!("../../../Cargo.toml");
        let pin = format!("\nsqlx = {{ version = \"={}\"", SQLX_CLI.1);
        assert!(manifest.contains(&pin));
    }
}
