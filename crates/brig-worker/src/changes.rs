use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;
use brig_proto::worker::{
    Change, ChangeValues, DeclareRequest, DroppedChange, JudgementCall, JudgementCallKind,
    PlannedChange, Reviewer, RiskLevel, SensitiveArea,
};
use clap::{Args, ValueEnum};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::client::{Coordinator, UsageError, still_held};
use crate::tasks::{stage_in_words, words};

pub const PLAN_HELP: &str = "\
The file is TOML and holds a table for each Change, the lowest first: 1 to 12 for a pull-request \
Task. A report Task has no file.

  [[change]]
  key = \"schema\"             what every later call names it by: 1 to 32 bytes of lower-case
                             letters, digits and `-`, starting with a letter
  risk = \"medium\"            low, medium or high
  interface = false          whether it touches the interface
  areas = [\"money\"]          the Sensitive Areas it touches, when it touches any

  [[change.judgement_call]]  a table for each Judgement Call in it, at most 8
  kind = \"design\"            product or design
  chosen = \"...\"             one line of at most 500 bytes
  rejected = \"...\"           one line of at most 500 bytes

All the Changes together may take 64 KiB, which is less than every Judgement Call at its longest. \
Shorten a plan that is refused for its size, or leave Judgement Calls out and add them with \
`brig-worker declare` once the plan is accepted.

The plan of a pull-request Task can be handed in again, with another Attachment, whenever an \
implement Move is accepted. A Change that keeps its key keeps its results. Say again all that was \
declared about it, and any more: a lower Risk Level, a Sensitive Area that is left out or an \
interface that is no longer marked is refused, and only Judgement Calls can be left out, which stay \
all the same. A Change that is left out is dropped with its results. Every cause it gave for the \
Operator's review stays, and no later Change can have its key. All the plans for a Task may have 48 \
Changes between them.

Once the Verdict is to open, or the Operator has approved it, this drops the Verdict and the approval, \
also when the plan says nothing new. Make it then only when the pull requests cannot be opened \
without it. After a dropped approval every later Verdict has to be review-first.

";

pub const DECLARE_HELP: &str = "\
Values are only ever added: a Risk Level can be raised and not lowered, and nothing is taken away.

The file of a Judgement Call is TOML with these keys:

  kind = \"design\"            product or design
  chosen = \"...\"             one line of at most 500 bytes
  rejected = \"...\"           one line of at most 500 bytes

";

pub const AREAS_HELP: &str = "\
A Sensitive Area is one of these, by what the Change does and not by the name of a file:

  access-control         who can sign in, or what a signed-in party may do
  security-controls      a secret, cryptography, or a protection that is in place
  money                  what is charged, to whom, or what is free
  release-pipeline       what runs on a pull request, or what publishes
  deployment             where or how the software runs
  unasked-scripts        code that runs without being called by name
  new-dependencies       a dependency or other code of a third party that was not there
  database-schema        the database schema, or stored data in bulk
  messages-to-people     what is sent to real people, to whom or when
  personal-data          personal or confidential data that goes somewhere new
  agent-rules            what tells agents what to do, or decides how changes are reviewed
  weakened-verification  the bar the Change is measured against, lowered

Any other name is one that the repository's own instructions give: 1 to 48 bytes of lower-case \
letters, digits and `-`, starting with a letter, and at most 8 for each Change. The answer lists it under Custom Sensitive \
Areas, and so it does a name from the list that is misspelt.";

#[derive(Clone, Copy, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Risk {
    Low,
    Medium,
    High,
}

impl From<Risk> for RiskLevel {
    fn from(risk: Risk) -> Self {
        match risk {
            Risk::Low => Self::Low,
            Risk::Medium => Self::Medium,
            Risk::High => Self::High,
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    Product,
    Design,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    change: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    key: String,
    risk: Risk,
    interface: bool,
    #[serde(default)]
    areas: Vec<String>,
    #[serde(default)]
    judgement_call: Vec<Call>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    kind: Kind,
    chosen: String,
    rejected: String,
}

impl From<Call> for JudgementCall {
    fn from(call: Call) -> Self {
        let kind = match call.kind {
            Kind::Product => JudgementCallKind::Product,
            Kind::Design => JudgementCallKind::Design,
        };
        Self {
            kind: kind.into(),
            chosen: call.chosen,
            rejected: call.rejected,
        }
    }
}

impl From<Entry> for PlannedChange {
    fn from(entry: Entry) -> Self {
        let (sensitive_areas, custom_sensitive_areas) = told_apart(entry.areas);
        Self {
            key: entry.key,
            values: Some(ChangeValues {
                risk_level: RiskLevel::from(entry.risk).into(),
                sensitive_areas,
                custom_sensitive_areas,
                judgement_calls: entry.judgement_call.into_iter().map(Into::into).collect(),
                touches_interface: entry.interface,
            }),
        }
    }
}

fn told_apart(names: Vec<String>) -> (Vec<i32>, Vec<String>) {
    let (mut listed, mut custom) = (Vec::new(), Vec::new());
    for name in names {
        match listed_area(&name) {
            Some(area) => listed.push(area.into()),
            None => custom.push(name),
        }
    }
    (listed, custom)
}

pub fn listed_area(name: &str) -> Option<SensitiveArea> {
    (1..)
        .map_while(|number| SensitiveArea::try_from(number).ok())
        .find(|&area| area_in_words(area) == name)
}

pub fn area_in_words(area: SensitiveArea) -> String {
    words(area.as_str_name(), "SENSITIVE_AREA_")
}

pub fn read_plan(file: &Path) -> Result<Vec<PlannedChange>, UsageError> {
    let plan: Plan = read_toml(file)?;
    Ok(plan.change.into_iter().map(Into::into).collect())
}

pub fn read_toml<T: DeserializeOwned>(file: &Path) -> Result<T, UsageError> {
    let path = file.to_owned();
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(source) => return Err(UsageError::NotReadable { path, source }),
    };
    toml::from_str(&text).map_err(|source| UsageError::NotToml {
        path,
        source: Box::new(source),
    })
}

#[derive(Args)]
#[group(id = "values", required = true, multiple = true)]
pub struct Values {
    #[arg(long, value_enum, value_name = "LEVEL")]
    #[arg(help = "Its Risk Level from now on, which is not lower than the one it has")]
    risk: Option<Risk>,
    #[arg(long = "area", value_name = "NAME")]
    #[arg(help = "A Sensitive Area it touches; repeatable")]
    areas: Vec<String>,
    #[arg(long, help = "It touches the interface")]
    interface: bool,
    #[arg(long, value_name = "FILE")]
    #[arg(help = "A TOML file with a Judgement Call made in it")]
    judgement_call: Option<PathBuf>,
}

pub async fn declare(task_id: i64, change: &str, values: &Values) -> Result<()> {
    let judgement_call = match &values.judgement_call {
        None => None,
        Some(file) => Some(read_toml::<Call>(file)?.into()),
    };
    let (sensitive_areas, custom_sensitive_areas) = told_apart(values.areas.clone());
    let request = DeclareRequest {
        task_id,
        change: change.into(),
        risk_level: values.risk.map(|risk| RiskLevel::from(risk).into()),
        sensitive_areas,
        custom_sensitive_areas,
        judgement_call,
        touches_interface: values.interface,
    };
    let answer = Coordinator::from_environment()?
        .call(async |client| client.declare(request.clone()).await)
        .await?;
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    print_changes(&mut stdout, answer.change.as_slice())?;
    Ok(())
}

pub fn print_changes(out: &mut impl Write, changes: &[Change]) -> io::Result<()> {
    if !changes.is_empty() {
        writeln!(out, "Changes:")?;
    }
    for change in changes {
        writeln!(out, "  {}", change.key)?;
        let Some(values) = &change.values else {
            continue;
        };
        match change.stage {
            Some(_) => writeln!(out, "    Stage: {}", stage_in_words(change.stage()))?,
            None => writeln!(out, "    Stage: none left, the Change is through")?,
        }
        let level = words(values.risk_level().as_str_name(), "RISK_LEVEL_");
        writeln!(out, "    Risk Level: {level}")?;
        let interface = if values.touches_interface {
            "yes"
        } else {
            "no"
        };
        writeln!(out, "    Touches the interface: {interface}")?;
        print_commits(out, change)?;
        print_results(out, change)?;
        print_areas(out, values)?;
        print_judgement_calls(out, values)?;
    }
    Ok(())
}

pub fn print_dropped_changes(out: &mut impl Write, dropped: &[DroppedChange]) -> io::Result<()> {
    if !dropped.is_empty() {
        writeln!(
            out,
            "Dropped Changes, whose causes for the Operator's review stay:"
        )?;
    }
    for change in dropped {
        writeln!(out, "  {}", change.key)?;
        let values = change.values.clone().unwrap_or_default();
        if values.risk_level() == RiskLevel::High {
            writeln!(out, "    Risk Level: high")?;
        }
        print_areas(out, &values)?;
        print_judgement_calls(out, &values)?;
        if change.is_watched {
            writeln!(out, "    A Watched Path matched")?;
        }
    }
    Ok(())
}

fn print_judgement_calls(out: &mut impl Write, values: &ChangeValues) -> io::Result<()> {
    for call in &values.judgement_calls {
        let kind = words(call.kind().as_str_name(), "JUDGEMENT_CALL_KIND_");
        writeln!(out, "    Judgement Call: {kind}")?;
        writeln!(out, "      Chosen: {}", call.chosen)?;
        writeln!(out, "      Rejected: {}", call.rejected)?;
    }
    Ok(())
}

fn print_commits(out: &mut impl Write, change: &Change) -> io::Result<()> {
    if let (Some(base), Some(head)) = (&change.base, &change.head) {
        writeln!(out, "    Base: {base}")?;
        writeln!(out, "    Head: {head}")?;
    }
    if change.is_due_again {
        writeln!(
            out,
            "    Due again: what is below it has changed, so it needs another implement Move"
        )?;
    }
    Ok(())
}

fn print_results(out: &mut impl Write, change: &Change) -> io::Result<()> {
    let standing = |round, is_current| {
        let mark = if is_current { "" } else { ", out of date" };
        format!("round {round}{mark}")
    };
    if let Some(checks) = &change.checks {
        let result = words(checks.result().as_str_name(), "CHECKS_RESULT_");
        let standing = standing(checks.round, checks.is_current);
        writeln!(out, "    Checks: {result}, {standing}")?;
    }
    let needed: Vec<_> = change.required_reviews().map(reviewer_in_words).collect();
    writeln!(out, "    Reviews needed: {}", needed.join(", "))?;
    for review in &change.reviews {
        let reviewer = reviewer_in_words(review.reviewer());
        let result = words(review.result().as_str_name(), "REVIEW_RESULT_");
        let standing = standing(review.round, review.is_current);
        writeln!(out, "    Review of {reviewer}: {result}, {standing}")?;
    }
    Ok(())
}

fn reviewer_in_words(reviewer: Reviewer) -> String {
    words(reviewer.as_str_name(), "REVIEWER_")
}

pub fn print_planned_areas(out: &mut impl Write, changes: &[PlannedChange]) -> io::Result<()> {
    if !changes.is_empty() {
        writeln!(out, "Changes:")?;
    }
    for change in changes {
        writeln!(out, "  {}", change.key)?;
        if let Some(values) = &change.values {
            print_areas(out, values)?;
        }
    }
    Ok(())
}

fn print_areas(out: &mut impl Write, values: &ChangeValues) -> io::Result<()> {
    let listed: Vec<_> = values.sensitive_areas().map(area_in_words).collect();
    if !listed.is_empty() {
        writeln!(out, "    Sensitive Areas: {}", listed.join(", "))?;
    }
    let custom = &values.custom_sensitive_areas;
    if !custom.is_empty() {
        writeln!(out, "    Custom Sensitive Areas: {}", custom.join(", "))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_help_names_every_area_of_the_list() {
        let named: Vec<_> = AREAS_HELP
            .lines()
            .filter_map(|line| line.strip_prefix("  ")?.split_whitespace().next())
            .collect();
        let listed: Vec<_> = (1..)
            .map_while(|number| SensitiveArea::try_from(number).ok())
            .map(area_in_words)
            .collect();
        assert_eq!(named, listed);
    }
}
