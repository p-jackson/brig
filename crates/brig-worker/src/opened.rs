use std::io::{self, Write};
use std::path::Path;

use anyhow::{Context, Result};
use brig_proto::Mark;
use brig_proto::worker::{Approval, OpenedChange, OpenedRequest, PullRequest};
use serde::Deserialize;

use crate::changes::read_toml;
use crate::client::{Coordinator, still_held};

pub const OPENED_HELP: &str = "\
The file is TOML and holds a table for each Change the Verdict named, once its pull request is open:

  [[change]]
  key = \"schema\"            its key in the plan
  url = \"...\"               the pull request, as https://github.com/<owner>/<repo>/pull/<number> and
                            nothing more, in the Repository of the Task
  branch = \"schema\"         the branch it is opened from, without refs/heads/, at most 200 bytes
  head = \"...\"              the commit that branch ends at, in full, which has to be the one the
                            Verdict named

It is accepted after a Verdict to open, or one that the Operator approved, and at no other time. \
New commits drop both: when a push needs them, as for a pre-push hook or branch protection, make \
another implement Move, and the Task goes through its checks to a new Verdict. After a dropped \
approval that one has to be review-first. When no commit can fix the push, say that you are stuck, \
which keeps the approval.

After a Verdict to open the pull requests are drafts. After an approval they are ready for review. \
A Change that went into a pull request \
that was open already names that one, with the new commit. The Coordinator does not ask GitHub about \
any of them: it hands them to whoever works on what depends on this Task.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opened {
    change: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    key: String,
    url: String,
    branch: String,
    head: String,
}

impl From<Entry> for OpenedChange {
    fn from(entry: Entry) -> Self {
        Self {
            change: entry.key,
            url: entry.url,
            branch: entry.branch,
            head: entry.head,
        }
    }
}

pub async fn make(task_id: i64, file: &Path) -> Result<()> {
    let Opened { change } = read_toml(file)?;
    let request = OpenedRequest {
        task_id,
        changes: change.into_iter().map(Into::into).collect(),
    };
    let answer = Coordinator::from_environment()?
        .call(async |client| client.opened(request.clone()).await)
        .await?;
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    print_complete(&mut stdout, task_id)?;
    Ok(())
}

pub fn print_approval(out: &mut impl Write, approval: &Approval) -> io::Result<()> {
    for unread in &approval.unread_attachment_ids {
        writeln!(
            out,
            "Read this before you open anything: `brig-worker attachment {unread}` prints what the \
             Operator wrote on the Task and you have not read"
        )?;
    }
    writeln!(
        out,
        "Approved by the Operator: open the pull requests ready for review, not as drafts, from \
         exactly these commits, and then report them with `brig-worker opened`"
    )?;
    for approved in &approval.commits {
        writeln!(out, "  {}  {}", approved.change, approved.commit)?;
    }
    writeln!(
        out,
        "An implement or plan Move drops this approval: its commits are ones nobody approved, so the \
         Operator reviews the Task again. When no commit can fix what fails, `brig-worker stuck` \
         keeps the approval"
    )
}

pub fn print_dropped_approval(out: &mut impl Write) -> io::Result<()> {
    writeln!(
        out,
        "An earlier approval was dropped: this Worker revised the Task after the Operator had \
         approved it. That approval allows nothing any more, and every later Verdict has to be \
         review-first"
    )
}

pub fn print_complete(out: &mut impl Write, task_id: i64) -> io::Result<()> {
    writeln!(
        out,
        "Task {task_id} is complete: `brig-worker next` asks for another"
    )
}

pub fn print_pull_requests(
    out: &mut impl Write,
    of: &str,
    pull_requests: &[PullRequest],
) -> Result<()> {
    let Some(PullRequest { worker, .. }) = pull_requests.first() else {
        return Ok(());
    };
    writeln!(out, "Pull requests{of}:")?;
    for PullRequest {
        change, url, head, ..
    } in pull_requests
    {
        writeln!(out, "  {change}  {url}  at {head}")?;
    }
    writeln!(out, "Their branches:")?;
    let branches = pull_requests.iter();
    let branches = branches.map(|each| format!("{}: {}", each.change, each.branch));
    let branches: Vec<_> = branches.collect();
    write!(out, "{}", new_mark()?.around(worker, &branches.join("\n")))?;
    Ok(())
}

pub fn new_mark() -> Result<Mark> {
    let mut bits = [0; 16];
    getrandom::fill(&mut bits).context("could not mark the text as a Worker's")?;
    Ok(Mark::from_random_bits(bits))
}
