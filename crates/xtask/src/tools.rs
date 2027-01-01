use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Result;

use crate::process::{cargo, run};

const CARGO_DENY: (&str, &str) = ("cargo-deny", "0.22.3");
const CARGO_FUZZ: (&str, &str) = ("cargo-fuzz", "0.13.2");
const CARGO_NEXTEST: (&str, &str) = ("cargo-nextest", "0.9.154");
const SQLX_CLI: (&str, &str) = ("sqlx-cli", "0.9.1");
const TOPCOAT_CLI: (&str, &str) = ("topcoat-cli", "0.12.1");
const TYPOS: (&str, &str) = ("typos-cli", "1.53.0");

pub struct Tools {
    root: PathBuf,
}

impl Tools {
    pub fn install(root: &Path) -> Result<Self> {
        let sqlite_only = ["--no-default-features", "--features", "sqlite"];
        Self::install_each(
            root,
            &[
                (CARGO_DENY, &[]),
                (CARGO_NEXTEST, &[]),
                (SQLX_CLI, &sqlite_only),
                (TOPCOAT_CLI, &[]),
                (TYPOS, &[]),
            ],
        )
    }

    pub fn install_for_building(root: &Path) -> Result<Self> {
        Self::install_each(root, &[(TOPCOAT_CLI, &[])])
    }

    pub fn install_for_fuzzing(root: &Path) -> Result<Self> {
        Self::install_each(root, &[(CARGO_FUZZ, &[])])
    }

    fn install_each(root: &Path, packages: &[((&str, &str), &[&str])]) -> Result<Self> {
        for &((package, version), features) in packages {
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

    pub fn cargo_fuzz(&self) -> Command {
        self.command("cargo-fuzz")
    }

    pub fn cargo_nextest(&self) -> Command {
        self.command("cargo-nextest")
    }

    pub fn cargo_sqlx(&self) -> Command {
        self.command("cargo-sqlx")
    }

    pub fn topcoat(&self) -> Command {
        self.command("topcoat")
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
    fn a_library_and_its_program_have_the_same_version() {
        let manifest = include_str!("../../../Cargo.toml");
        for (library, (_, version)) in [("sqlx", SQLX_CLI), ("topcoat", TOPCOAT_CLI)] {
            let pin = format!("\n{library} = {{ version = \"={version}\"");
            assert!(manifest.contains(&pin), "{library}");
        }
    }
}
