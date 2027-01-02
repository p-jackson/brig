use std::collections::BTreeSet;

use brig_coordinator::{Task, Verdict};
use brig_domain::{
    Cause, ChangeKey, ChangeValues, JudgementCall, MatchedPath, Stage, TaskId, TaskState,
    unformatted,
};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, link_attrs};
use topcoat::view::{View, component, view};

use crate::address::{Address, PANEL};
use crate::standing::stage_in_words;

struct Shown<'a> {
    cause: Cause,
    change: Option<&'a str>,
    is_dropped: bool,
    details: Details<'a>,
}

enum Details<'a> {
    None,
    Areas(Vec<String>, &'a BTreeSet<String>),
    Calls(&'a [JudgementCall]),
    Paths(&'a [MatchedPath], usize),
    Stage(Stage, bool),
    Base(&'a str),
}

fn shown<'a>(task: &'a Task, verdict: &'a Verdict) -> Vec<Shown<'a>> {
    let mut all = Vec::new();
    for of_change in &verdict.causes {
        let change = of_change.change.as_ref().map(ChangeKey::as_str);
        let is_planned = task.changes.iter().any(|it| Some(&*it.key) == change);
        for &cause in &of_change.causes {
            all.push(Shown {
                cause,
                change,
                is_dropped: change.is_some() && !is_planned,
                details: change.map_or(Details::None, |key| Details::of(task, key, cause)),
            });
        }
    }
    all
}

impl<'a> Details<'a> {
    fn of(task: &'a Task, key: &str, cause: Cause) -> Self {
        let planned = task.changes.iter().find(|change| change.key == key);
        let dropped = task.dropped_changes.iter().find(|change| change.key == key);
        let values = planned.map(|change| &change.values);
        let Some(values) = values.or(dropped.map(|change| &change.values)) else {
            return Self::None;
        };
        let built = planned.and_then(|change| change.implemented.as_ref());
        match cause {
            Cause::SensitiveArea => Self::areas(values),
            Cause::JudgementCall => Self::Calls(&values.judgement_calls),
            Cause::WatchedPath => {
                if let Some(dropped) = dropped {
                    let shown = dropped.watched_paths.len();
                    let more = dropped.all_watched_paths.saturating_sub(shown);
                    Self::Paths(&dropped.watched_paths, more)
                } else {
                    Self::Paths(built.map_or(&[], |built| &built.watched_paths), 0)
                }
            }
            Cause::NotThrough => {
                let is_due_again = built.is_some_and(|built| built.is_due_again);
                let stage = planned.and_then(|change| change.stage);
                stage.map_or(Self::None, |stage| Self::Stage(stage, is_due_again))
            }
            Cause::BaseNotChecked => {
                let base = built.map(|built| built.base.as_str());
                base.map_or(Self::None, Self::Base)
            }
            Cause::HighRisk
            | Cause::CriterionNotMet
            | Cause::FindingOpen
            | Cause::RoundsExhausted
            | Cause::SentBack
            | Cause::ApprovalDropped => Self::None,
        }
    }

    fn areas(values: &'a ChangeValues) -> Self {
        let areas = values.sensitive_areas.iter();
        let areas = areas.map(|area| area.as_str().replace('-', " "));
        Self::Areas(areas.collect(), &values.custom_sensitive_areas)
    }
}

pub const fn cause_in_words(cause: Cause) -> &'static str {
    match cause {
        Cause::HighRisk => "High Risk Level",
        Cause::SensitiveArea => "Sensitive Area",
        Cause::JudgementCall => "Judgement Call",
        Cause::CriterionNotMet => "A criterion is not met",
        Cause::FindingOpen => "A blocking finding is still open",
        Cause::RoundsExhausted => "All rounds are used",
        Cause::WatchedPath => "Watched Path",
        Cause::NotThrough => "Not through",
        Cause::SentBack => "You sent this Task back before",
        Cause::ApprovalDropped => "Your approval was dropped",
        Cause::BaseNotChecked => "The base could not be checked",
    }
}

fn found_or_said(cause: Cause, worker: &str) -> String {
    if cause.is_found_by_coordinator() {
        "found by the Coordinator".into()
    } else {
        format!("said by Worker {worker}")
    }
}

fn matched_in_words(path: &MatchedPath) -> String {
    let files = if path.matches == 1 { "file" } else { "files" };
    let listed = path.files.len();
    if u64::try_from(listed).is_ok_and(|listed| listed < path.matches) {
        format!("{} {files}, {listed} listed", path.matches)
    } else {
        format!("{} {files}", path.matches)
    }
}

#[component]
pub async fn command_of_review(cx: &Cx, task: TaskId) -> Result<impl View> {
    Ok(view! {
        <p class="command">
            <code id="review-command">"brig review " (task.to_string())</code>
            " "
            <button type="button" data-copies="review-command">"Copy"</button>
        </p>
    })
}

#[component]
pub async fn why_it_came(cx: &Cx, task: &Task, address: &Address) -> Result<impl View> {
    let verdict = task.verdict.as_ref();
    let verdict = verdict.filter(|verdict| !verdict.causes.is_empty());
    let is_answered = task.summary.state != TaskState::WaitingForReview;
    Ok(view! {
        if let Some(verdict) = verdict {
            <h3 id="why">"Why it came to you"</h3>
            <p class="dim">
                "Verdict "
                (verdict.id.to_string())
                ", by Worker "
                (&verdict.worker)
                if is_answered {
                    ". It does not wait for you any more, and what is said below of each Change is how \
                     it stands now, not how it stood for this Verdict"
                }
                ". "
                <a (link_attrs(cx, address.opening(verdict.reasons, PANEL), PrefetchMode::Never))>
                    "Read its reasons"
                </a>
            </p>
            <ul class="causes" aria-labelledby="why">
                for cause in shown(task, verdict) {
                    one_cause(cause: cause, worker: &verdict.worker)
                }
            </ul>
        }
    })
}

#[component]
async fn one_cause(cx: &Cx, cause: Shown<'_>, worker: &str) -> Result<impl View> {
    let id = format!(
        "cause-{}.{}",
        cause.change.unwrap_or_default(),
        cause.cause.as_str()
    );
    let of = id.clone();
    let named = move |what: &str| format!("{of}.{what}");
    Ok(view! {
        <li id=(&id)>
            <p>
                <strong>(cause_in_words(cause.cause))</strong>
                if let Some(change) = cause.change {
                    ", Change "
                    <code>(change)</code>
                    if cause.is_dropped {
                        ", which is not in the plan any more"
                    }
                }
                " "
                <span class="dim">(found_or_said(cause.cause, worker))</span>
            </p>
            match &cause.details {
                Details::None => {},
                Details::Areas(areas, custom) => {
                    if !areas.is_empty() {
                        <p>(areas.join(", "))</p>
                    }
                    if !custom.is_empty() {
                        <p class="dim">"Named by the repository's own instructions, as the Worker says:"</p>
                        <ul class="files" aria-label="Custom Sensitive Areas">
                            for (at, area) in (1..).zip(*custom) {
                                <li id=(named(&format!("area-{at}")))><bdi>(unformatted(area))</bdi></li>
                            }
                        </ul>
                    }
                },
                Details::Calls(calls) => {
                    for (at, call) in (1..).zip(*calls) {
                        <dl class="call" id=(named(&at.to_string()))>
                            <dt>"Kind"</dt>
                            <dd>(call.kind.as_str())</dd>
                            <dt>"Chosen"</dt>
                            <dd data-untrusted=""><bdi>(unformatted(&call.chosen))</bdi></dd>
                            <dt>"Rejected"</dt>
                            <dd data-untrusted=""><bdi>(unformatted(&call.rejected))</bdi></dd>
                        </dl>
                    }
                },
                Details::Paths(paths, more) => {
                    for (at, path) in (1..).zip(*paths) {
                        <p id=(named(&at.to_string()))>
                            <code>(&path.pattern)</code>
                            " "
                            (&path.label)
                            <span class="dim">", " (matched_in_words(path))</span>
                        </p>
                        list_of_files(
                            files: &path.files,
                            of: named(&format!("{at}-file")),
                            label: format!("Files that match {}", path.pattern),
                        )
                    }
                    if *more > 0 {
                        <p class="dim">"Watched Paths not shown: " (more.to_string())</p>
                    }
                },
                Details::Stage(stage, is_due_again) => {
                    <p>
                        "Its Stage is "
                        (stage_in_words(*stage))
                        if *is_due_again {
                            ". Due again: what is below it has changed"
                        }
                    </p>
                },
                Details::Base(base) => {
                    <p>"The base is " <code>(*base)</code></p>
                    <p>
                        "Brig found it neither on the default branch of " <code>"origin"</code> ", \
                         as far as the checkout knows it, nor at the end of a dependency's pull \
                         request. A pull request may bring in commits below it, and no diff here \
                         shows them."
                    </p>
                },
            }
        </li>
    })
}

#[component]
pub async fn list_of_files(
    cx: &Cx,
    files: &[String],
    of: String,
    label: String,
) -> Result<impl View> {
    Ok(view! {
        if !files.is_empty() {
            <ul class="files" id=(format!("{of}s")) tabindex="0" aria-label=(label)>
                for (at, file) in (1..).zip(files) {
                    <li id=(format!("{of}-{at}"))><bdi>(unformatted(file))</bdi></li>
                }
            </ul>
        }
    })
}
