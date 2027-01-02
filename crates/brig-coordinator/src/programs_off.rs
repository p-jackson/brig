use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process;

use crate::Clock;
use crate::checkout::entries;
use crate::git::{GitError, LONGEST_SMALL_STEP, finish, safe_git, within};

const LONGEST_LIST_OF_SETTINGS: usize = 1024 * 1024;
const EVENTS: [&[u8]; 3] = [
    b"hook.post-checkout",
    b"hook.post-index-change",
    b"hook.reference-transaction",
];

/// Why the hooks that git's settings name could not be listed.
#[derive(Debug, thiserror::Error)]
#[error("could not list the hooks to switch off: {0}")]
pub struct ListHooksError(GitError);

/// A `git` like that of [`git_in`](crate::git_in) that also runs no hook, neither one in a hooks
/// directory nor one that git's settings name.
pub async fn git_without_hooks_in(directory: &Path) -> Result<process::Command, ListHooksError> {
    let clock = Clock::system();
    let list = ProgramsOff::in_the_settings_of(directory);
    let off = within(&clock, LONGEST_SMALL_STEP, list).await;
    Ok(off.map_err(ListHooksError)?.git_in(directory))
}

#[derive(Clone)]
pub struct ProgramsOff(Vec<(OsString, &'static str)>);

impl ProgramsOff {
    pub async fn in_the_settings_of(directory: &Path) -> Result<Self, GitError> {
        Self::in_the_settings_read_by(safe_git(directory)).await
    }

    pub async fn in_the_settings_read_by(mut git: process::Command) -> Result<Self, GitError> {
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

    pub fn and_all(mut self, others: Self) -> Self {
        self.0.extend(others.0);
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

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::implementing::tests::git;

    #[tokio::test]
    async fn every_program_that_the_settings_name_is_switched_off() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        git(path, &["init", "--quiet"]);
        let hook = |name: &[u8]| [b"[hook \"", name, b"\"]\n\tevent = pre-push\n"].concat();
        let names: [(&[u8], &[u8]); 8] = [
            (b"plain", b"plain"),
            (b"", b""),
            (b"Two words", b"Two words"),
            (b"a.b.", b"a.b."),
            (b"x=y", b"x=y"),
            (b"q\\\"q\\\\", b"q\"q\\"),
            (b"\xff\xc3", b"\xff\xc3"),
            (b"*", b"*"),
        ];
        let mut text = b"[core]\n\trepositoryformatversion = 0\n[include]\n\tpath = included\n[filter \"lfs\"]\n\tclean = x\n".to_vec();
        for (written, _) in names {
            text.extend(hook(written));
        }
        text.extend(b"[extensions]\n\tworktreeConfig = true\n");
        fs::write(path.join(".git/config"), text).unwrap();
        fs::write(path.join(".git/included"), hook(b"included")).unwrap();
        fs::write(path.join(".git/config.worktree"), hook(b"of a worktree")).unwrap();
        let off = ProgramsOff::in_the_settings_of(path).await.unwrap();
        let read_as = names.iter().map(|(_, name)| *name);
        let others = [&b"included"[..], b"of a worktree", b"reference-transaction"];
        for name in read_as.chain(others) {
            let full = [b"hook.", name, b".enabled"].concat();
            let full = OsStr::from_bytes(&full);
            let is_it = |(setting, value): &(OsString, _)| setting == full && *value == "false";
            assert!(off.0.iter().any(is_it), "{}", full.display());
        }
        assert!(off.0.contains(&("filter.lfs.clean".into(), "")));
    }
}
