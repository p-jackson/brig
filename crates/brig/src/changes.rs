use std::io::{self, Write};

use brig_domain::{
    ChecksResult, JudgementCallKind, ReviewResult, Reviewer, RiskLevel, SensitiveArea, Stage,
};
use brig_proto::{Mark, host};
use serde::Serialize;

use crate::attachment::WorkersText;
use crate::task::UNKNOWN;

#[derive(Serialize)]
pub struct Change {
    key: String,
    stage: Option<&'static str>,
    #[serde(flatten)]
    values: Values,
    base: Option<String>,
    head: Option<String>,
    is_due_again: bool,
    is_base_unchecked: bool,
    watched_paths: Vec<WatchedPath>,
    checks: Option<Checks>,
    required_reviews: Vec<&'static str>,
    reviews: Vec<Review>,
}

#[derive(Serialize)]
pub struct DroppedChange {
    key: String,
    #[serde(flatten)]
    values: Values,
    watched_paths: Vec<WatchedPath>,
    all_watched_paths: u32,
}

#[derive(Serialize)]
struct Values {
    risk_level: &'static str,
    touches_interface: bool,
    sensitive_areas: Vec<&'static str>,
    custom_sensitive_areas: Vec<WorkersText>,
    judgement_calls: Vec<JudgementCall>,
}

#[derive(Serialize)]
struct Checks {
    result: &'static str,
    round: u32,
    is_current: bool,
}

#[derive(Serialize)]
struct Review {
    reviewer: &'static str,
    result: &'static str,
    round: u32,
    is_current: bool,
}

impl From<host::LatestChecks> for Checks {
    fn from(checks: host::LatestChecks) -> Self {
        Self {
            result: ChecksResult::from_wire(checks.result()).map_or(UNKNOWN, ChecksResult::as_str),
            round: checks.round,
            is_current: checks.is_current,
        }
    }
}

impl From<host::LatestReview> for Review {
    fn from(review: host::LatestReview) -> Self {
        Self {
            reviewer: reviewer_in_words(review.reviewer()),
            result: ReviewResult::from_wire(review.result()).map_or(UNKNOWN, ReviewResult::as_str),
            round: review.round,
            is_current: review.is_current,
        }
    }
}

fn reviewer_in_words(reviewer: host::Reviewer) -> &'static str {
    Reviewer::from_wire(reviewer).map_or(UNKNOWN, Reviewer::as_str)
}

#[derive(Serialize)]
struct WatchedPath {
    pattern: String,
    label: String,
    files: Vec<WorkersText>,
    matches: u64,
}

#[derive(Serialize)]
struct JudgementCall {
    kind: &'static str,
    chosen: WorkersText,
    rejected: WorkersText,
}

fn text_of(worker: &str) -> impl Fn(String) -> WorkersText + Copy {
    move |text| WorkersText {
        worker: worker.into(),
        text,
    }
}

impl Values {
    fn of(worker: &str, values: host::ChangeValues) -> Self {
        let text = text_of(worker);
        let area = |area| SensitiveArea::from_wire(area).map_or(UNKNOWN, SensitiveArea::as_str);
        let kind = |call: &host::JudgementCall| {
            JudgementCallKind::from_wire(call.kind()).map_or(UNKNOWN, JudgementCallKind::as_str)
        };
        Self {
            risk_level: risk_in_words(values.risk_level()),
            touches_interface: values.touches_interface,
            sensitive_areas: values.sensitive_areas().map(area).collect(),
            custom_sensitive_areas: values
                .custom_sensitive_areas
                .into_iter()
                .map(text)
                .collect(),
            judgement_calls: values
                .judgement_calls
                .into_iter()
                .map(|call| JudgementCall {
                    kind: kind(&call),
                    chosen: text(call.chosen),
                    rejected: text(call.rejected),
                })
                .collect(),
        }
    }
}

fn watched_paths(worker: &str, paths: Vec<host::WatchedPathMatch>) -> Vec<WatchedPath> {
    let paths = paths.into_iter().map(|path| WatchedPath {
        pattern: path.pattern,
        label: path.label,
        files: path.files.into_iter().map(text_of(worker)).collect(),
        matches: path.matches,
    });
    paths.collect()
}

impl From<host::Change> for Change {
    fn from(change: host::Change) -> Self {
        let stage = change.stage.map(|_| change.stage());
        let required_reviews = change.required_reviews();
        let required_reviews = required_reviews.map(reviewer_in_words).collect();
        Self {
            stage: stage.map(|stage| Stage::from_wire(stage).map_or(UNKNOWN, Stage::as_str)),
            checks: change.checks.map(Into::into),
            required_reviews,
            reviews: change.reviews.into_iter().map(Into::into).collect(),
            values: Values::of(&change.worker, change.values.unwrap_or_default()),
            base: change.base,
            head: change.head,
            is_due_again: change.is_due_again,
            is_base_unchecked: change.is_base_unchecked,
            watched_paths: watched_paths(&change.worker, change.watched_paths),
            key: change.key,
        }
    }
}

impl From<host::DroppedChange> for DroppedChange {
    fn from(change: host::DroppedChange) -> Self {
        Self {
            values: Values::of(&change.worker, change.values.unwrap_or_default()),
            watched_paths: watched_paths(&change.worker, change.watched_paths),
            all_watched_paths: change.all_watched_paths,
            key: change.key,
        }
    }
}

pub fn risk_in_words(level: host::RiskLevel) -> &'static str {
    RiskLevel::from_wire(level).map_or(UNKNOWN, RiskLevel::as_str)
}

pub fn print_change(out: &mut impl Write, mark: &Mark, change: &Change) -> io::Result<()> {
    writeln!(out, "  {}", change.key)?;
    let stage = change.stage;
    let stage = stage.unwrap_or("none left, the Change is through");
    writeln!(out, "    Stage: {stage}")?;
    writeln!(out, "    Risk Level: {}", change.values.risk_level)?;
    let interface = if change.values.touches_interface {
        "yes"
    } else {
        "no"
    };
    writeln!(out, "    Touches the interface: {interface}")?;
    if let (Some(base), Some(head)) = (&change.base, &change.head) {
        writeln!(out, "    Base: {base}")?;
        writeln!(out, "    Head: {head}")?;
    }
    if change.is_base_unchecked {
        writeln!(
            out,
            "    Base not checked: a pull request may bring in commits below it that no diff here shows"
        )?;
    }
    if change.is_due_again {
        writeln!(out, "    Due again: what is below it has changed")?;
    }
    print_results(out, change)?;
    print_areas_and_calls(out, mark, &change.values)?;
    for path in &change.watched_paths {
        print_watched_path(out, mark, path)?;
    }
    Ok(())
}

pub fn print_dropped_changes(
    out: &mut impl Write,
    mark: &Mark,
    dropped: &[DroppedChange],
) -> io::Result<()> {
    if !dropped.is_empty() {
        writeln!(
            out,
            "Dropped Changes, whose causes for the Operator's review stay:"
        )?;
    }
    for change in dropped {
        writeln!(out, "  {}", change.key)?;
        if change.values.risk_level == RiskLevel::High.as_str() {
            writeln!(out, "    Risk Level: {}", change.values.risk_level)?;
        }
        print_areas_and_calls(out, mark, &change.values)?;
        for path in &change.watched_paths {
            print_watched_path(out, mark, path)?;
        }
        let shown = u32::try_from(change.watched_paths.len()).unwrap_or(u32::MAX);
        let more = change.all_watched_paths.saturating_sub(shown);
        if more > 0 {
            writeln!(out, "    Watched Paths not shown: {more}")?;
        }
    }
    Ok(())
}

fn print_areas_and_calls(out: &mut impl Write, mark: &Mark, values: &Values) -> io::Result<()> {
    if !values.sensitive_areas.is_empty() {
        let areas = values.sensitive_areas.join(", ");
        writeln!(out, "    Sensitive Areas: {areas}")?;
    }
    if let Some(WorkersText { worker, .. }) = values.custom_sensitive_areas.first() {
        let names = values.custom_sensitive_areas.iter();
        let names: Vec<_> = names.map(|name| name.text.as_str()).collect();
        writeln!(out, "    Custom Sensitive Areas:")?;
        write!(out, "{}", mark.around(worker, &names.join("\n")))?;
    }
    for call in &values.judgement_calls {
        writeln!(out, "    Judgement Call: {}", call.kind)?;
        let (chosen, rejected) = (&call.chosen, &call.rejected);
        let text = format!("Chosen: {}\nRejected: {}", chosen.text, rejected.text);
        write!(out, "{}", mark.around(&chosen.worker, &text))?;
    }
    Ok(())
}

fn print_results(out: &mut impl Write, change: &Change) -> io::Result<()> {
    let standing = |round, is_current| {
        let mark = if is_current { "" } else { ", out of date" };
        format!("round {round}{mark}")
    };
    if let Some(checks) = &change.checks {
        let standing = standing(checks.round, checks.is_current);
        writeln!(out, "    Checks: {}, {standing}", checks.result)?;
    }
    let needed = change.required_reviews.join(", ");
    writeln!(out, "    Reviews needed: {needed}")?;
    for review in &change.reviews {
        let Review {
            reviewer, result, ..
        } = review;
        let standing = standing(review.round, review.is_current);
        writeln!(out, "    Review of {reviewer}: {result}, {standing}")?;
    }
    Ok(())
}

fn print_watched_path(out: &mut impl Write, mark: &Mark, path: &WatchedPath) -> io::Result<()> {
    let (pattern, label, matches) = (&path.pattern, &path.label, path.matches);
    let files = if matches == 1 { "file" } else { "files" };
    let listed = path.files.len();
    let listed = if u64::try_from(listed).is_ok_and(|listed| listed < matches) {
        format!(", {listed} listed")
    } else {
        String::new()
    };
    writeln!(
        out,
        "    Watched Path: {pattern}  {label}  {matches} {files}{listed}"
    )?;
    if let Some(WorkersText { worker, .. }) = path.files.first() {
        let files: Vec<_> = path.files.iter().map(|file| file.text.as_str()).collect();
        write!(out, "{}", mark.around(worker, &files.join("\n")))?;
    }
    Ok(())
}
