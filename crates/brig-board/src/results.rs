use std::collections::BTreeMap;

use brig_coordinator::{Attachment, HandedIn, Task, TaskChange};
use brig_domain::{AttachmentId, Examination, Outcome, Reviewer};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{View, component, view};

pub type Moves = BTreeMap<AttachmentId, HandedIn>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counting {
    Counts,
    OutOfDate,
    EarlierRound,
    EarlierClaim,
    NotInThePlan,
}

impl Counting {
    pub const fn in_words(self) -> Option<&'static str> {
        match self {
            Self::Counts => None,
            Self::OutOfDate => Some("out of date"),
            Self::EarlierRound => Some("an earlier round"),
            Self::EarlierClaim => Some("an earlier Claim"),
            Self::NotInThePlan => Some("the Change is not in the plan any more"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Results {
    pub outcomes: BTreeMap<Examination, Outcome>,
    pub round: u32,
    pub counting: Counting,
}

impl Results {
    pub fn of(task: &Task, attachment: AttachmentId, moves: &Moves) -> Option<Self> {
        let handed_in = moves.get(&attachment)?;
        let result = handed_in.result.as_ref()?;
        let key = handed_in.change.as_deref();
        let change = task.changes.iter().find(|it| Some(&*it.key) == key);
        let counting = if !handed_in.is_under_latest_claim {
            Counting::EarlierClaim
        } else if let Some(change) = change {
            let mut latest = result.latest.iter();
            if result.latest.is_empty() {
                Counting::EarlierRound
            } else if latest.any(|&examination| still_counts(change, examination)) {
                Counting::Counts
            } else {
                Counting::OutOfDate
            }
        } else {
            Counting::NotInThePlan
        };
        Some(Self {
            outcomes: result.outcomes.clone(),
            round: result.round,
            counting,
        })
    }
}

pub fn still_counts(change: &TaskChange, examination: Examination) -> bool {
    let is_built = change.implemented.as_ref();
    let is_built = is_built.is_some_and(|built| !built.is_due_again);
    is_built
        && match examination {
            Examination::Checks => change.checks.is_some_and(|checks| checks.is_current),
            Examination::Review(reviewer) => {
                let mut reviews = change.reviews.iter();
                reviews.any(|review| review.reviewer == reviewer && review.is_current)
            }
        }
}

pub fn change_of<'a>(attachment: &'a Attachment, moves: &'a Moves) -> Option<&'a str> {
    let handed_in = moves.get(&attachment.id);
    let named = handed_in.and_then(|handed_in| handed_in.change.as_deref());
    named.or(attachment.change.as_deref())
}

pub struct Group<'a> {
    pub change: Option<&'a str>,
    pub is_in_the_plan: bool,
    pub attachments: Vec<&'a Attachment>,
}

pub fn grouped<'a>(task: &'a Task, moves: &'a Moves) -> Vec<Group<'a>> {
    let planned = task.changes.iter().map(|change| Some(change.key.as_str()));
    let mut groups: Vec<_> = [None]
        .into_iter()
        .chain(planned)
        .map(|change| Group {
            change,
            is_in_the_plan: true,
            attachments: Vec::new(),
        })
        .collect();
    for attachment in &task.attachments {
        let change = change_of(attachment, moves);
        let group = groups.iter_mut().find(|group| group.change == change);
        if let Some(group) = group {
            group.attachments.push(attachment);
        } else {
            groups.push(Group {
                change,
                is_in_the_plan: false,
                attachments: vec![attachment],
            });
        }
    }
    groups.retain(|group| !group.attachments.is_empty());
    groups
}

pub const fn examined(examination: Examination) -> &'static str {
    match examination {
        Examination::Checks => "checks",
        Examination::Review(Reviewer::Code) => "code",
        Examination::Review(Reviewer::Security) => "security",
        Examination::Review(Reviewer::Interface) => "interface",
    }
}

pub const fn outcome_in_words(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Passed => "passed",
        Outcome::NoneFound => "none found",
        Outcome::CouldNotRun => "could not run",
        Outcome::Missing => "not done",
        Outcome::NotPassed => "not passed",
    }
}

#[component]
pub async fn marks(cx: &Cx, results: &Results) -> Result<impl View> {
    let counts = results.counting == Counting::Counts;
    Ok(view! {
        <span class="marks">
            for (&examination, &outcome) in &results.outcomes {
                <span
                    if counts {
                        data-outcome=(outcome_in_words(outcome))
                    }
                >
                    (examined(examination))
                    " "
                    (outcome_in_words(outcome))
                </span>
                " "
            }
            <span>
                "round "
                (results.round.to_string())
                if let Some(words) = results.counting.in_words() {
                    ", "
                    (words)
                }
            </span>
        </span>
    })
}

#[cfg(test)]
mod tests {
    use brig_coordinator::{HandedInResult, ImplementedChange, LatestChecks};
    use brig_domain::{
        AttachmentLabel, ChangeValues, ChecksResult, RiskLevel, Stage, TaskId, TaskState,
    };

    use super::*;
    use crate::standing::tests::{claim, task};

    fn change(key: &str, is_current: bool, is_due_again: bool) -> TaskChange {
        TaskChange {
            worker: "ada".into(),
            key: key.into(),
            values: ChangeValues {
                risk_level: RiskLevel::Low,
                sensitive_areas: [].into(),
                custom_sensitive_areas: [].into(),
                judgement_calls: Vec::new(),
                touches_interface: false,
            },
            implemented: Some(ImplementedChange {
                base: "a".repeat(40),
                head: "b".repeat(40),
                size: None,
                is_due_again,
                watched_paths: Vec::new(),
            }),
            stage: None,
            checks: Some(LatestChecks {
                result: ChecksResult::Pass,
                round: 2,
                is_current,
            }),
            reviews: Vec::new(),
            required_reviews: vec![Reviewer::Code],
        }
    }

    fn a_task(changes: Vec<TaskChange>, attachments: &[(i64, Option<&str>)]) -> Task {
        let attachments = attachments.iter().map(|&(id, change)| Attachment {
            id: AttachmentId(id),
            task: TaskId(9),
            label: AttachmentLabel::Checks,
            worker: Some("ada".into()),
            change: change.map(Into::into),
        });
        Task {
            summary: task(TaskState::Claimed, Some(claim(Some(Stage::Checks), None))),
            description: None,
            dependencies: Vec::new(),
            attachments: attachments.collect(),
            cancel_reason: None,
            stuck_reasons: Vec::new(),
            changes,
            dropped_changes: Vec::new(),
            verdict: None,
            report: None,
        }
    }

    fn checks_of(change: &str, is_latest: bool, is_under_latest_claim: bool) -> HandedIn {
        HandedIn {
            change: Some(change.into()),
            is_under_latest_claim,
            result: Some(HandedInResult {
                round: 2,
                outcomes: [(Examination::Checks, Outcome::Passed)].into(),
                latest: is_latest
                    .then_some(Examination::Checks)
                    .into_iter()
                    .collect(),
            }),
        }
    }

    #[test]
    fn a_result_counts_only_while_it_is_the_latest_on_the_commit_there_is_now() {
        let changes = vec![
            change("api", true, false),
            change("moved", false, false),
            change("due", true, true),
        ];
        let task = a_task(changes, &[]);
        let id = AttachmentId(1);
        for (handed_in, expected) in [
            (checks_of("api", true, true), Counting::Counts),
            (checks_of("api", false, true), Counting::EarlierRound),
            (checks_of("api", false, false), Counting::EarlierClaim),
            (checks_of("moved", true, true), Counting::OutOfDate),
            (checks_of("due", true, true), Counting::OutOfDate),
            (checks_of("dropped", true, true), Counting::NotInThePlan),
        ] {
            let results = Results::of(&task, id, &[(id, handed_in)].into());
            assert_eq!(results.unwrap().counting, expected);
        }
        let plan = HandedIn {
            change: None,
            is_under_latest_claim: true,
            result: None,
        };
        assert_eq!(Results::of(&task, id, &[(id, plan)].into()), None);
        assert_eq!(Results::of(&task, id, &Moves::new()), None);
    }

    #[test]
    fn attachments_are_grouped_by_the_change_their_move_was_about() {
        let changes = vec![change("low", true, false), change("high", true, false)];
        let attachments = [
            (1, None),
            (2, Some("gone")),
            (3, Some("high")),
            (4, None),
            (5, Some("low")),
            (6, None),
        ];
        let task = a_task(changes, &attachments);
        let moves = [(AttachmentId(4), checks_of("low", true, true))].into();
        let groups = grouped(&task, &moves);
        let shown: Vec<_> = groups
            .iter()
            .map(|group| {
                let ids = group.attachments.iter().map(|each| each.id.0);
                (group.change, group.is_in_the_plan, ids.collect::<Vec<_>>())
            })
            .collect();
        let expected = [
            (None, true, vec![1, 6]),
            (Some("low"), true, vec![4, 5]),
            (Some("high"), true, vec![3]),
            (Some("gone"), false, vec![2]),
        ];
        assert_eq!(shown, expected);
    }
}
