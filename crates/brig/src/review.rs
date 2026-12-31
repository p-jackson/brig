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
    is_edited: bool,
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
            is_edited: answer.is_edited,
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
    if json {
        return print_json(&review);
    }
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{}", review.path)?;
    let width = widest(review.changes.iter().map(|change| change.key.clone()));
    for Change { key, base, head } in &review.changes {
        writeln!(stdout, "{key:<width$}  git diff {base}..{head}")?;
    }
    if review.is_edited {
        let commit = &review.commit;
        let is_newest = review.changes.last().map(|change| &change.head) == Some(commit);
        warn(&if is_newest {
            "the worktree has changes of yours, so it was left as it is".into()
        } else {
            format!(
                "the worktree has changes of yours, so it was left at {commit}, which is not the \
                 newest: undo them or delete the directory, then run this again"
            )
        });
    }
    Ok(())
}
