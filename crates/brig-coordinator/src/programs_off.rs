use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process;

use crate::checkout::entries;
use crate::git::{GitError, finish, safe_git};

const LONGEST_LIST_OF_SETTINGS: usize = 1024 * 1024;
const EVENTS: [&[u8]; 3] = [
    b"hook.post-checkout",
    b"hook.post-index-change",
    b"hook.reference-transaction",
];

#[derive(Clone)]
pub struct ProgramsOff(Vec<(OsString, &'static str)>);

impl ProgramsOff {
    pub async fn in_the_settings_of(directory: &Path) -> Result<Self, GitError> {
        let mut git = safe_git(directory);
        git.args(["config", "--null", "--name-only", "--get-regexp"])
            .arg(r"^(filter|hook)\..*\.");
        let configured = finish(git, &b""[..], LONGEST_LIST_OF_SETTINGS).await?;
        let configured = if configured.found_nothing() {
            Vec::new()
        } else {
            configured.answer()?
        };
        let configured = entries(&configured).filter_map(|name| {
            let end = name.iter().rposition(|&byte| byte == b'.')?;
            name.get(..end)
        });
        let programs: BTreeSet<&[u8]> = EVENTS.into_iter().chain(configured).collect();
        let mut off = Vec::new();
        for program in programs {
            let settings: &[_] = if program.starts_with(b"hook.") {
                &[(".enabled", "false")]
            } else {
                &[
                    (".clean", ""),
                    (".smudge", ""),
                    (".process", ""),
                    (".required", "false"),
                ]
            };
            for &(name, value) in settings {
                let mut full = OsStr::from_bytes(program).to_owned();
                full.push(name);
                off.push((full, value));
            }
        }
        Ok(Self(off))
    }

    pub fn and(mut self, settings: &[&'static str]) -> Self {
        self.0.extend(settings.iter().filter_map(|setting| {
            let (name, value) = setting.split_once('=')?;
            Some((name.into(), value))
        }));
        self
    }

    pub fn git_in(&self, directory: &Path) -> process::Command {
        let mut git = safe_git(directory);
        git.env("GIT_CONFIG_COUNT", self.0.len().to_string());
        for (index, (name, value)) in self.0.iter().enumerate() {
            git.env(format!("GIT_CONFIG_KEY_{index}"), name)
                .env(format!("GIT_CONFIG_VALUE_{index}"), value);
        }
        git
    }
}
