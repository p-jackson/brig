use std::io::{self, Write};
use std::path::Path;

use anyhow::Result;
use brig_proto::worker::{Cause, CausesOfChange, ChangeInVerdict, Recommendation, VerdictRequest};
use serde::Deserialize;

use crate::changes::read_toml;
use crate::client::{Coordinator, still_held};
use crate::opened::print_approval;
use crate::tasks::{print_accepted_next, print_stage, words};

pub const VERDICT_HELP: &str = "\
The file is TOML and holds what this Worker recommends, and a table for each Change of the plan:

  recommendation = \"open\"   open the pull requests, or review-first to have the Operator review
                            the Changes before that
  reasons = 9               the id of an Attachment labelled verdict-reasons, which says why

  [[change]]
  key = \"schema\"            its key in the plan
  commit = \"...\"            its recorded head, in full; left out when it is not built on the head
                            that the Change below has now
  read = true               whether the Operator should read it
  files = [\"schema.sql\"]    the files of it to read, when not all of it is: at most 50 paths from
                            the repository's root, each at most 1,024 bytes
  causes = [\"finding-open\"] the causes for a review that only this Worker can say, when there are
                            any

  criterion-not-met   the Change does not meet a criterion it should
  finding-open        a blocking finding on it is still open
  rounds-exhausted    it used all its rounds

The Coordinator finds the other causes itself: a high Risk Level, a Sensitive Area or a Judgement \
Call that was declared, a Watched Path that matched, a Change that is not through, that the \
Operator sent the Task back before, that an approval of the Operator's was dropped by a later \
Move, and that the base of the lowest Change could not be checked against `origin`. What was declared and what matched count for a Change that a \
later plan dropped too, which has no table here. `open` is \
refused while there is any cause, and the refusal lists them all. `review-first` is refused when \
there is none. It can be made once the lowest Change that is not through is built, and the ones \
above that may be left unbuilt.

The whole file may take 64 KiB, which is less than every Change with 50 paths at their longest. \
Leave `files` out of a Change that is to be read whole.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    recommendation: Recommended,
    reasons: i64,
    change: Vec<Entry>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Recommended {
    Open,
    ReviewFirst,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    key: String,
    commit: Option<String>,
    read: bool,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    causes: Vec<Stated>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Stated {
    CriterionNotMet,
    FindingOpen,
    RoundsExhausted,
}

impl From<Entry> for ChangeInVerdict {
    fn from(entry: Entry) -> Self {
        let causes = entry.causes.into_iter().map(|cause| match cause {
            Stated::CriterionNotMet => Cause::CriterionNotMet,
            Stated::FindingOpen => Cause::FindingOpen,
            Stated::RoundsExhausted => Cause::RoundsExhausted,
        });
        Self {
            change: entry.key,
            commit: entry.commit,
            should_be_read: entry.read,
            files: entry.files,
            causes: causes.map(Into::into).collect(),
        }
    }
}

pub async fn make(task_id: i64, file: &Path) -> Result<()> {
    let verdict: Verdict = read_toml(file)?;
    let recommendation = match verdict.recommendation {
        Recommended::Open => Recommendation::Open,
        Recommended::ReviewFirst => Recommendation::ReviewFirst,
    };
    let request = VerdictRequest {
        task_id,
        recommendation: recommendation.into(),
        changes: verdict.change.into_iter().map(Into::into).collect(),
        reasons_attachment_id: verdict.reasons,
    };
    let answer = Coordinator::from_environment()?
        .call(async |client| client.verdict(request.clone()).await)
        .await?;
    let accepted_next: Vec<_> = answer.accepted_next().collect();
    let stage = answer.stage.map(|_| answer.stage());
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    match stage {
        Some(stage) => print_stage(&mut stdout, stage, None, None)?,
        None => print_waiting(&mut stdout, task_id)?,
    }
    if let Some(approval) = &answer.approval {
        print_approval(&mut stdout, approval)?;
    }
    print_accepted_next(&mut stdout, &accepted_next)?;
    Ok(())
}

pub fn print_waiting(out: &mut impl Write, task_id: i64) -> io::Result<()> {
    writeln!(
        out,
        "Waiting for the Operator's review: `brig-worker wait --task {task_id}` until it ends"
    )
}

pub fn print_causes(out: &mut impl Write, causes: &[CausesOfChange]) -> io::Result<()> {
    if !causes.is_empty() {
        writeln!(out, "Causes:")?;
    }
    for causes in causes {
        let said = causes.said_by_worker();
        let said = said.map(|cause| (cause, "said by this Worker"));
        let found = causes.found_by_coordinator();
        let found = found.map(|cause| (cause, "found by the Coordinator"));
        for (cause, by) in said.chain(found) {
            let about = causes.change.as_deref().unwrap_or("the whole Task");
            let cause = words(cause.as_str_name(), "CAUSE_");
            writeln!(out, "  {about}: {cause}, {by}")?;
        }
    }
    Ok(())
}
