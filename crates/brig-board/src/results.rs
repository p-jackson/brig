use std::collections::BTreeMap;

use brig_coordinator::{Attachment, HandedIn, Task, TaskChange};
use brig_domain::{AttachmentId, Examination, Outcome, Reviewer};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{View, component, view};

pub const EXAMINATIONS: [Examination; 4] = [
    Examination::Checks,
    Examination::Review(Reviewer::Code),
    Examination::Review(Reviewer::Security),
    Examination::Review(Reviewer::Interface),
];

pub type Moves = BTreeMap<AttachmentId, HandedIn>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counting {
    Counts,
    OutOfDate,
    EarlierRound,
    Replaced,
    EarlierClaim,
    NotInThePlan,
}

impl Counting {
    pub const fn in_words(self) -> Option<&'static str> {
        match self {
            Self::Counts => None,
            Self::OutOfDate => Some("out of date"),
            Self::EarlierRound => Some("an earlier round"),
            Self::Replaced => Some("replaced since"),
            Self::EarlierClaim => Some("an earlier Claim"),
            Self::NotInThePlan => Some("the Change is not in the plan any more"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Results {
    pub outcomes: BTreeMap<Examination, (Outcome, Counting)>,
    pub round: u32,
}

impl Results {
    pub fn of(task: &Task, attachment: AttachmentId, moves: &Moves) -> Option<Self> {
        let handed_in = moves.get(&attachment)?;
        let result = handed_in.result.as_ref()?;
        let key = handed_in.change.as_deref();
        let change = task.changes.iter().find(|it| Some(&*it.key) == key);
        let counting = |examination| {
            if !handed_in.is_under_latest_claim {
                return Counting::EarlierClaim;
            }
            let Some(change) = change else {
                return Counting::NotInThePlan;
            };
            if result.latest.contains(&examination) {
                if still_counts(change, examination) {
                    Counting::Counts
                } else {
                    Counting::OutOfDate
                }
            } else if latest_round(change, examination) == Some(result.round) {
                Counting::Replaced
            } else {
                Counting::EarlierRound
            }
        };
        let outcomes = result.outcomes.iter();
        let outcomes = outcomes.map(|(&it, &outcome)| (it, (outcome, counting(it))));
        Some(Self {
            outcomes: outcomes.collect(),
            round: result.round,
        })
    }

    pub fn count(&self) -> bool {
        let mut outcomes = self.outcomes.values();
        outcomes.any(|(_, counting)| *counting == Counting::Counts)
    }

    fn all_stand_alike(&self) -> Option<Counting> {
        let mut countings = self.outcomes.values().map(|(_, counting)| *counting);
        let first = countings.next()?;
        countings.all(|counting| counting == first).then_some(first)
    }
}

fn latest_round(change: &TaskChange, examination: Examination) -> Option<u32> {
    match examination {
        Examination::Checks => change.checks.map(|checks| checks.round),
        Examination::Review(reviewer) => {
            let mut reviews = change.reviews.iter();
            let latest = reviews.find(|review| review.reviewer == reviewer);
            latest.map(|review| review.round)
        }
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

pub enum Examined {
    NotNeeded,
    NotDone,
    Done {
        outcome: Outcome,
        round: u32,
        counts: bool,
    },
}

impl Examined {
    pub fn of(change: &TaskChange, examination: Examination) -> Self {
        let (latest, is_needed) = match examination {
            Examination::Checks => {
                let checks = change.checks;
                (checks.map(|it| (it.result.into(), it.round)), true)
            }
            Examination::Review(reviewer) => {
                let mut reviews = change.reviews.iter();
                let review = reviews.find(|review| review.reviewer == reviewer);
                let is_needed = change.required_reviews.contains(&reviewer);
                (review.map(|it| (it.result.into(), it.round)), is_needed)
            }
        };
        match latest {
            Some((outcome, round)) => Self::Done {
                outcome,
                round,
                counts: still_counts(change, examination),
            },
            None if is_needed => Self::NotDone,
            None => Self::NotNeeded,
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
    let alike = results.all_stand_alike();
    let apart = move |counting: Counting| counting.in_words().filter(|_| alike.is_none());
    Ok(view! {
        <span class="marks">
            for (&examination, &(outcome, counting)) in &results.outcomes {
                <span
                    if counting == Counting::Counts {
                        data-outcome=(outcome_in_words(outcome))
                    } else {
                        class="past"
                    }
                >
                    (examined(examination))
                    " "
                    (outcome_in_words(outcome))
                    if let Some(words) = apart(counting) {
                        ", "
                        (words)
                    }
                </span>
                " "
            }
            <span>
                "round "
                (results.round.to_string())
                if let Some(words) = alike.and_then(Counting::in_words) {
                    ", "
                    (words)
                }
            </span>
        </span>
    })
}

#[cfg(test)]
pub mod tests {
    use brig_coordinator::{HandedInResult, ImplementedChange, LatestChecks, LatestReview};
    use brig_domain::{
        AttachmentLabel, ChangeValues, ChecksResult, ReviewResult, RiskLevel, Stage, TaskId,
        TaskState,
    };

    use super::*;
    use crate::standing::tests::{claim, task};

    pub fn change(key: &str, is_current: bool, is_due_again: bool) -> TaskChange {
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
                is_base_unchecked: false,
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
            outcomes: BTreeMap::new(),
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
            (checks_of("api", false, true), Counting::Replaced),
            (checks_of("api", false, false), Counting::EarlierClaim),
            (checks_of("moved", true, true), Counting::OutOfDate),
            (checks_of("due", true, true), Counting::OutOfDate),
            (checks_of("dropped", true, true), Counting::NotInThePlan),
        ] {
            let results = Results::of(&task, id, &[(id, handed_in)].into()).unwrap();
            assert_eq!(results.all_stand_alike(), Some(expected));
            assert_eq!(results.count(), expected == Counting::Counts);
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
    fn each_result_of_a_shared_attachment_stands_for_itself() {
        let [code, interface] = [Reviewer::Code, Reviewer::Interface];
        let mut api = change("api", true, false);
        api.reviews = [(code, 2), (interface, 1)]
            .map(|(reviewer, round)| LatestReview {
                reviewer,
                result: ReviewResult::Pass,
                round,
                is_current: true,
            })
            .into();
        let [code, interface] = [code, interface].map(Examination::Review);
        let shared = |round| HandedIn {
            change: Some("api".into()),
            is_under_latest_claim: true,
            result: Some(HandedInResult {
                round,
                outcomes: [(code, Outcome::NotPassed), (interface, Outcome::Passed)].into(),
                latest: [interface].into(),
            }),
        };
        let task = a_task(vec![api], &[]);
        let id = AttachmentId(1);
        for (round, expected) in [(1, Counting::EarlierRound), (2, Counting::Replaced)] {
            let results = Results::of(&task, id, &[(id, shared(round))].into()).unwrap();
            let outcomes = [
                (code, (Outcome::NotPassed, expected)),
                (interface, (Outcome::Passed, Counting::Counts)),
            ];
            assert_eq!(results.outcomes, outcomes.into());
            assert_eq!(results.all_stand_alike(), None);
            assert!(results.count());
        }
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
