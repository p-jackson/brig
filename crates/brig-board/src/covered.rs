use brig_coordinator::{Task, TaskChange, Verdict};
use brig_domain::{ChangeInVerdict, ChangeKey, CoveredCommits, Outcome};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{View, component, view};

use crate::results::{EXAMINATIONS, Examined, examined, outcome_in_words};
use crate::verdict::cause_in_words;

pub const FELL_SHORT: &str = "fell-short";
const DIGITS_OF_A_SHORT_COMMIT: usize = 12;

pub fn short_commit(commit: &str) -> &str {
    commit.get(..DIGITS_OF_A_SHORT_COMMIT).unwrap_or(commit)
}

pub struct Coverage<'a> {
    commits: CoveredCommits,
    worker: &'a str,
    fell_short: Vec<FellShort<'a>>,
}

#[derive(Debug, PartialEq, Eq)]
struct FellShort<'a> {
    change: &'a str,
    results: Vec<(Option<Outcome>, String)>,
}

impl<'a> Coverage<'a> {
    pub fn of(task: &'a Task, verdict: &'a Verdict) -> std::result::Result<Self, &'a ChangeKey> {
        let commits = verdict.commits()?;
        let worker = task.changes.first();
        let fell_short = task.changes.iter().filter_map(|change| {
            let mut stated = verdict.changes.iter();
            let stated = stated.find(|(key, _)| key.as_str() == change.key);
            FellShort::of(change, stated.map(|(_, stated)| stated))
        });
        Ok(Self {
            commits,
            worker: worker.map_or("", |change| &change.worker),
            fell_short: fell_short.collect(),
        })
    }
}

impl<'a> FellShort<'a> {
    fn of(change: &'a TaskChange, stated: Option<&ChangeInVerdict>) -> Option<Self> {
        let results = EXAMINATIONS.into_iter().filter_map(|examination| {
            let of = examined(examination);
            match Examined::of(change, examination) {
                Examined::NotNeeded
                | Examined::Done {
                    outcome: Outcome::Passed,
                    counts: true,
                    ..
                } => None,
                Examined::NotDone => {
                    let outcome = Outcome::Missing;
                    Some((Some(outcome), format!("{of} {}", outcome_in_words(outcome))))
                }
                Examined::Done {
                    outcome, counts, ..
                } => {
                    let words = format!("{of} {}", outcome_in_words(outcome));
                    Some(if counts {
                        (Some(outcome), words)
                    } else {
                        (None, format!("{words}, out of date"))
                    })
                }
            }
        });
        let causes = stated.into_iter().flat_map(|stated| &stated.causes);
        let causes = causes.map(|&cause| (None, cause_in_words(cause).to_owned()));
        let results: Vec<_> = results.chain(causes).collect();
        (!results.is_empty()).then_some(Self {
            change: &change.key,
            results,
        })
    }
}

#[component]
pub async fn what_it_covers(cx: &Cx, coverage: &Coverage<'_>) -> Result<impl View> {
    Ok(view! {
        <p>
            "Approving opens pull requests, ready for review, from exactly these commits:"
        </p>
        <ul class="covered" aria-label="Commits an approval covers">
            for covered in coverage.commits.as_slice() {
                <li>
                    <code>(covered.change.as_str())</code>
                    " at "
                    <code title=(covered.commit.as_str())>
                        (short_commit(covered.commit.as_str()))
                    </code>
                </li>
            }
        </ul>
        <div id=(FELL_SHORT)>
            if coverage.fell_short.is_empty() {
                <p>
                    "Everything passed, as Worker "
                    (coverage.worker)
                    " reports it: the checks and each review that a Change needs."
                </p>
            } else {
                <p>
                    <strong class="warning">"Not everything passed"</strong>
                    ", as Worker "
                    (coverage.worker)
                    " reports it:"
                </p>
                <ul class="fell-short">
                    for change in &coverage.fell_short {
                        <li>
                            <code>(change.change)</code>
                            " "
                            <span class="marks">
                                for (outcome, words) in &change.results {
                                    <span
                                        if let Some(outcome) = outcome {
                                            data-outcome=(outcome_in_words(*outcome))
                                        }
                                    >
                                        (words)
                                    </span>
                                    " "
                                }
                            </span>
                        </li>
                    }
                </ul>
            }
        </div>
    })
}

#[component]
pub async fn not_offered(cx: &Cx, change: &ChangeKey) -> Result<impl View> {
    Ok(view! {
        <p id="not-offered">
            "You cannot approve this Verdict: its Change "
            <code>(change.as_str())</code>
            " is not built. Send the Task back to have that Change built or left out, or reject it."
        </p>
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use brig_coordinator::LatestReview;
    use brig_domain::{Cause, ChecksResult, ReviewResult, Reviewer};

    use super::*;
    use crate::results::tests::change;

    fn stated(causes: BTreeSet<Cause>) -> ChangeInVerdict {
        ChangeInVerdict {
            commit: Some("b".repeat(40).parse().unwrap()),
            should_be_read: true,
            files: Vec::new(),
            causes,
        }
    }

    fn words(change: &TaskChange, causes: &[Cause]) -> Vec<String> {
        let stated = stated(causes.iter().copied().collect());
        let short = FellShort::of(change, Some(&stated));
        let results = short.map_or(Vec::new(), |short| short.results);
        results.into_iter().map(|(_, words)| words).collect()
    }

    fn reviewed(reviewer: Reviewer, result: ReviewResult, is_current: bool) -> LatestReview {
        LatestReview {
            reviewer,
            result,
            round: 2,
            is_current,
        }
    }

    #[test]
    fn whatever_is_not_a_pass_that_counts_is_named() {
        let mut change = change("api", true, false);
        assert_eq!(words(&change, &[]), ["code not done"]);
        change.reviews = vec![reviewed(Reviewer::Code, ReviewResult::Pass, true)];
        assert_eq!(words(&change, &[]), [""; 0]);
        change.checks.as_mut().unwrap().result = ChecksResult::NoneFound;
        change.reviews = vec![reviewed(Reviewer::Code, ReviewResult::CouldNotRun, true)];
        assert_eq!(
            words(&change, &[]),
            ["checks none found", "code could not run"]
        );
        change.checks.as_mut().unwrap().result = ChecksResult::Fail;
        change.reviews = vec![
            reviewed(Reviewer::Code, ReviewResult::Pass, false),
            reviewed(Reviewer::Interface, ReviewResult::Changes, true),
        ];
        let expected = [
            "checks not passed",
            "code passed, out of date",
            "interface not passed",
            "A criterion is not met",
            "A blocking finding is still open",
            "All rounds are used",
        ];
        let causes = [
            Cause::CriterionNotMet,
            Cause::FindingOpen,
            Cause::RoundsExhausted,
        ];
        assert_eq!(words(&change, &causes), expected);
    }
}
