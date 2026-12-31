use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_proto::host::{OpenReviewRequest, OpenReviewResponse};
use serde::Serialize;

use crate::client::{WORKTREE_CALL_LIMIT, call_within};
use crate::output::{print_json, warn};
use crate::task::widest;

#[derive(Serialize)]
struct Review {
    path: String,
    commit: String,
    edit: Option<String>,
    checkout: String,
    settings_that_may_run_its_files: Vec<String>,
    changes: Vec<Change>,
}

#[derive(Serialize)]
struct Change {
    key: String,
    base: String,
    head: String,
}

impl From<OpenReviewResponse> for Review {
    fn from(answer: OpenReviewResponse) -> Self {
        let changes = answer.changes.into_iter();
        Self {
            path: answer.path,
            commit: answer.commit,
            edit: answer.edit,
            checkout: answer.checkout,
            settings_that_may_run_its_files: answer.settings_that_may_run_its_files,
            changes: changes
                .map(|change| Change {
                    key: change.key,
                    base: change.base,
                    head: change.head,
                })
                .collect(),
        }
    }
}

pub fn open(paths: &Paths, task_id: i64, json: bool) -> Result<()> {
    let request = OpenReviewRequest { task_id };
    let answer = call_within(WORKTREE_CALL_LIMIT, paths, async |client| {
        client.open_review(request).await
    })?;
    let review = Review::from(answer);
    let checkout = quoted(&review.checkout);
    if !review.settings_that_may_run_its_files.is_empty() {
        let settings = review.settings_that_may_run_its_files.join("`, `");
        warn(&format!(
            "do not run git in the worktree yet: `{settings}` may name a program by a relative \
             path, and then even `git status`, or a shell prompt that calls git, runs the \
             Worker's file. Read a diff with `git -C {checkout} diff <base>..<head>`, or give the setting \
             the absolute path of a program"
        ));
    }
    if json {
        return print_json(&review);
    }
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{}", review.path)?;
    if review.changes.is_empty() {
        writeln!(stdout, "commit  {}", review.commit)?;
    }
    let width = widest(review.changes.iter().map(|change| change.key.clone()));
    for Change { key, base, head } in &review.changes {
        writeln!(stdout, "{key:<width$}  git diff {base}..{head}")?;
    }
    if let Some(edit) = &review.edit {
        let commit = &review.commit;
        let is_newest = review
            .changes
            .last()
            .is_none_or(|change| change.head == *commit);
        warn(&if is_newest {
            format!("you changed the worktree ({edit}), so it was left as it is")
        } else {
            let path = quoted(&review.path);
            format!(
                "you changed the worktree ({edit}), so it was left at {commit}, which is not the \
                 newest. To throw away what is there and go on, run `git -C {checkout} worktree \
                 remove --force --force {path}`, delete the directory if it is still there, and \
                 run this again"
            )
        });
    }
    Ok(())
}

fn quoted(path: &str) -> String {
    let is_plain = |letter: char| letter.is_alphanumeric() || "/._-+@".contains(letter);
    if path.chars().all(is_plain) {
        path.into()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}
