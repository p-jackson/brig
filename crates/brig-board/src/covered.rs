use brig_coordinator::{Task, TaskChange, Verdict};
use brig_domain::{ChangeInVerdict, ChangeKey, CoveredCommits, Outcome};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{View, component, view};

use crate::results::{Examined, examined, outcome_in_words};
use crate::verdict::cause_in_words;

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

    pub fn warning(&self) -> Option<String> {
        let (short, all) = (self.fell_short.len(), self.commits.as_slice().len());
        let changes = if all == 1 { "Change" } else { "Changes" };
        (short > 0).then(|| format!("Not everything passed: {short} of {all} {changes}"))
    }

    fn how_many(&self) -> String {
        match self.commits.as_slice().len() {
            1 => "this 1 commit".into(),
            count => format!("these {count} commits, and no others"),
        }
    }
}

impl<'a> FellShort<'a> {
    fn of(change: &'a TaskChange, stated: Option<&ChangeInVerdict>) -> Option<Self> {
        let outcomes = change.outcomes.iter();
        let short = outcomes.filter(|(_, outcome)| **outcome != Outcome::Passed);
        let results = short.map(|(&examination, &outcome)| {
            let of = examined(examination);
            let counted = (Some(outcome), format!("{of} {}", outcome_in_words(outcome)));
            match Examined::of(change, examination) {
                Examined::Done { outcome, .. } if counted.0 == Some(Outcome::Missing) => {
                    let words = outcome_in_words(outcome);
                    (None, format!("{of} {words}, out of date"))
                }
                _ => counted,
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
            "Approving opens pull requests, ready for review, from exactly "
            (coverage.how_many())
            ":"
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
        <div>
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
    use brig_domain::{Cause, Examination, ReviewResult, Reviewer};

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
    fn the_outcomes_say_what_fell_short_and_an_old_result_is_called_out_of_date() {
        const CODE: Examination = Examination::Review(Reviewer::Code);
        const INTERFACE: Examination = Examination::Review(Reviewer::Interface);
        let mut change = change("api", true, false);
        assert_eq!(words(&change, &[]), [""; 0]);
        change.outcomes = [
            (Examination::Checks, Outcome::Passed),
            (CODE, Outcome::Missing),
        ]
        .into();
        assert_eq!(words(&change, &[]), ["code not done"]);
        change.reviews = vec![reviewed(Reviewer::Code, ReviewResult::Pass, false)];
        assert_eq!(words(&change, &[]), ["code passed, out of date"]);
        change
            .reviews
            .push(reviewed(Reviewer::Security, ReviewResult::Pass, false));
        assert_eq!(words(&change, &[]), ["code passed, out of date"]);
        let security = Examination::Review(Reviewer::Security);
        change.reviews = vec![reviewed(Reviewer::Security, ReviewResult::Changes, false)];
        change.outcomes = [(security, Outcome::Missing)].into();
        assert_eq!(words(&change, &[]), ["security not passed, out of date"]);
        change.outcomes = [
            (Examination::Checks, Outcome::NoneFound),
            (CODE, Outcome::NotPassed),
            (INTERFACE, Outcome::CouldNotRun),
        ]
        .into();
        let causes = [
            Cause::CriterionNotMet,
            Cause::FindingOpen,
            Cause::RoundsExhausted,
        ];
        let expected = [
            "checks none found",
            "code not passed",
            "interface could not run",
            "A criterion is not met",
            "A blocking finding is still open",
            "All rounds are used",
        ];
        assert_eq!(words(&change, &causes), expected);
    }

    #[test]
    fn the_warning_counts_the_changes_that_fell_short() {
        let coverage = |short: usize, all: usize| {
            let keys: Vec<_> = (0..all).map(|number| format!("change-{number}")).collect();
            let stated = stated([].into());
            let keys = keys
                .into_iter()
                .map(|key| ChangeKey::try_from(key).unwrap());
            let keys: Vec<_> = keys.collect();
            let fell_short = (0..short).map(|_| FellShort {
                change: "api",
                results: Vec::new(),
            });
            Coverage {
                commits: CoveredCommits::of(keys.iter().map(|key| (key, &stated))).unwrap(),
                worker: "ada",
                fell_short: fell_short.collect(),
            }
        };
        assert_eq!(coverage(0, 3).warning(), None);
        for (short, all, expected) in [
            (1, 1, "Not everything passed: 1 of 1 Change"),
            (1, 3, "Not everything passed: 1 of 3 Changes"),
            (12, 12, "Not everything passed: 12 of 12 Changes"),
        ] {
            assert_eq!(coverage(short, all).warning().unwrap(), expected);
        }
        assert_eq!(coverage(0, 1).how_many(), "this 1 commit");
        let twelve = "these 12 commits, and no others";
        assert_eq!(coverage(0, 12).how_many(), twelve);
    }
}
