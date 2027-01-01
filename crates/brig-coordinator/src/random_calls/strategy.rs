use brig_proto::host;
use brig_proto::worker::{
    AddAttachmentRequest, AttachmentLabel, Cause, ChangeInVerdict, ChangeValues, CheckInRequest,
    ChecksRequest, ChecksResult, ConfirmStartRequest, DeclareRequest, GetAttachmentRequest,
    GetTaskRequest, HelloRequest, ImplementRequest, JudgementCall, JudgementCallKind,
    ListProjectTasksRequest, NextTaskRequest, OpenedChange, OpenedRequest, PlanRequest,
    PlannedChange, Recommendation, ReportRequest, ResumeRequest, ReviewResult, Reviewer,
    ReviewerResult, RiskLevel, SelfReviewRequest, SensitiveArea, StuckRequest, TaskKind,
    VerdictRequest, WaitRequest,
};
use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use proptest::sample::{Index, select, subsequence};
use proptest::strategy::Union;
use proptest_state_machine::ReferenceStateMachine;

use super::commits;
use super::model::{
    Call, Change, Claim, Document, Due, HostSide, NewTask, PENDING, REPOSITORIES, Step, WORKERS,
    Which, World, key_on, pull_requests_of, worker_words,
};
use super::requests::{NOWHERE, Request};
use super::spoil::{splits, spoiled};

const NINE_MINUTES: u32 = 540_000;
const LETTERS: [char; 4] = ['a', 'b', 'c', 'd'];
pub const LABELS: [AttachmentLabel; 7] = [
    AttachmentLabel::Plan,
    AttachmentLabel::Evidence,
    AttachmentLabel::Checks,
    AttachmentLabel::SelfReview,
    AttachmentLabel::VerdictReasons,
    AttachmentLabel::Report,
    AttachmentLabel::FollowUp,
];

pub struct Workers;

impl ReferenceStateMachine for Workers {
    type State = World;
    type Transition = Step;

    fn init_state() -> BoxedStrategy<World> {
        let kinds = [
            (0, Some(0), TaskKind::PullRequest),
            (1, Some(0), TaskKind::PullRequest),
            (0, Some(1), TaskKind::Report),
            (1, None, TaskKind::Report),
            (0, Some(1), TaskKind::PullRequest),
            (0, Some(0), TaskKind::PullRequest),
            (1, Some(1), TaskKind::PullRequest),
            (0, None, TaskKind::Report),
            (1, Some(0), TaskKind::PullRequest),
            (0, Some(0), TaskKind::Report),
        ];
        let all: Vec<_> = (0..kinds.len())
            .map(|index| {
                let (project, repository, kind) = kinds[index];
                let earlier = kinds.iter().zip(1_i64..).take(index);
                let earlier = earlier.filter(|((other, ..), _)| *other == project);
                let earlier: Vec<_> = earlier.map(|(_, id)| id).collect();
                let latest: Vec<_> = earlier.last().copied().into_iter().collect();
                let latest = Just(latest);
                let most = earlier.len().min(1);
                let depends_on = prop_oneof![latest, subsequence(earlier, 0..=most)];
                let minimum_risk = match kind {
                    TaskKind::PullRequest => option::weighted(0.1, Just(RiskLevel::Medium)).boxed(),
                    _ => Just(None).boxed(),
                };
                let priority = select(vec![
                    host::Priority::Normal,
                    host::Priority::Low,
                    host::Priority::High,
                ]);
                (depends_on, minimum_risk, priority).prop_map(
                    move |(depends_on, minimum_risk, priority)| NewTask {
                        project,
                        repository,
                        kind,
                        priority,
                        minimum_risk,
                        depends_on,
                    },
                )
            })
            .collect();
        all.prop_map(World::new).boxed()
    }

    fn transitions(world: &World) -> BoxedStrategy<Step> {
        let weights = [12, 6, 6, 4, 1];
        let calls = (0..WORKERS.len()).zip(weights).map(|(worker, weight)| {
            let call = if worker == PENDING {
                any_call(world, worker)
            } else {
                let again = Just(Step::MakesItsLastMoveAgain(worker));
                let sensible = sensible_call(world, worker);
                let claim = world.held_claim(worker);
                let is_at_the_end = claim.is_some_and(|claim| {
                    claim.is_to_open() || (!claim.changes.is_empty() && claim.first_due().is_none())
                });
                let spoiling = if is_at_the_end { 24 } else { 5 };
                prop_oneof![
                    16 => sensible.clone(),
                    spoiling => spoiled_call(world, sensible),
                    2 => out_of_turn(world, worker),
                    5 => any_call(world, worker),
                    1 => again,
                ]
                .boxed()
            };
            let is_idle = world.held_claim(worker).is_none() || world.is_waiting(worker);
            (if is_idle { weight.min(2) } else { weight }, call)
        });
        let calls = Union::new_weighted(calls.collect());
        let claims = world.ids().filter_map(|id| world.claim_on(id));
        let waiting = claims.filter(|claim| claim.waits_for_review());
        let acts = waiting
            .map(|claim| if claim.was_approval_dropped { 12 } else { 4 })
            .max();
        let acts = acts.unwrap_or(1);
        prop_oneof![20 => calls, acts => host_side(world)].boxed()
    }

    fn apply(mut world: World, step: &Step) -> World {
        world.take(step);
        world
    }
}

fn host_side(world: &World) -> BoxedStrategy<Step> {
    let mut acts = vec![];
    for id in world.ids() {
        let task = world.task(id).unwrap();
        if task.is_complete || task.is_cancelled {
            continue;
        }
        acts.extend([(2, HostSide::Guides, id), (1, HostSide::Cancels, id)]);
        if let Some(claim) = world.claim_on(id) {
            acts.extend([(12, HostSide::Guides, id), (6, HostSide::Releases, id)]);
            if claim.waits_for_review() {
                acts.extend([(160, HostSide::SendsBack, id), (40, HostSide::Rejects, id)]);
                let weight = match claim.may_be_approved() {
                    false => 20,
                    true if claim.was_approval_dropped => 480,
                    true => 200,
                };
                acts.push((weight, HostSide::Approves, id));
            }
        }
    }
    acts.extend([(1, HostSide::SendsBack, 1), (1, HostSide::Approves, 1)]);
    let steps = acts.into_iter();
    let steps = steps.map(|(weight, does, id)| (weight, Just(Step::HostSide(does, id))));
    Union::new_weighted(steps.collect()).boxed()
}

fn call(
    world: &World,
    worker: usize,
    attachments: &[Document],
    request: impl Strategy<Value = Request> + 'static,
) -> BoxedStrategy<Step> {
    let attachments = attachments.to_vec();
    let task = world.latest_claim(worker).map_or(0, |claim| claim.task);
    request
        .prop_map(move |request| {
            Step::Call(Call {
                worker,
                task: Which::Held,
                attachments: attachments.clone(),
                request: request.about(task, 0),
            })
        })
        .boxed()
}

fn spoiled_call(world: &World, sensible: BoxedStrategy<Step>) -> BoxedStrategy<Step> {
    let world = world.clone();
    (sensible, any::<Index>(), any::<Index>())
        .prop_map(move |(step, which, commit)| spoiled(&world, step, which, commit))
        .boxed()
}

fn out_of_turn(world: &World, worker: usize) -> BoxedStrategy<Step> {
    let claim = world.held_claim(worker);
    let Some(claim) = claim.filter(|claim| !claim.changes.is_empty()) else {
        return any_call(world, worker);
    };
    let any_change = 0..claim.changes.len();
    let built = any_change
        .clone()
        .filter(|&position| claim.changes[position].built.is_some());
    let built: Vec<_> = built.collect();
    let attach_first = |label, request| attach_first(world, worker, label, request);
    let mut moves = vec![
        attach_first(AttachmentLabel::VerdictReasons, recommendation(claim)),
        attach_first(
            AttachmentLabel::Evidence,
            Union::new(any_change.clone().map(|position| build(claim, position))).boxed(),
        ),
        attach_first(
            AttachmentLabel::SelfReview,
            Union::new(any_change.map(|position| review(&claim.changes[position]))).boxed(),
        ),
    ];
    let changes = claim.changes.iter().map(|change| {
        let (key, values) = change.values();
        let values = Some(values);
        PlannedChange { key, values }
    });
    let plan = PlanRequest {
        changes: changes.collect(),
        ..Default::default()
    };
    let splits = splits(world, claim, &plan);
    if !splits.is_empty() {
        moves.push(attach_first(AttachmentLabel::Plan, select(splits).boxed()));
    }
    if claim.has_a_dropped_verdict() {
        let opens = Just(pull_requests(world, claim));
        moves.push(call(world, worker, &[], opens));
    }
    if !built.is_empty() {
        let checks = built.into_iter().map(|position| check(claim, position));
        moves.push(attach_first(
            AttachmentLabel::Checks,
            Union::new(checks).boxed(),
        ));
    }
    Union::new(moves).boxed()
}

fn sensible_call(world: &World, worker: usize) -> BoxedStrategy<Step> {
    let just = |request| call(world, worker, &[], Just(request));
    let Some(claim) = world.held_claim(worker) else {
        return just(Request::NextTask(NextTaskRequest::default()));
    };
    if !claim.is_confirmed() {
        let confirms = just(Request::ConfirmStart(ConfirmStartRequest::default()));
        let plans = attach_first(world, worker, AttachmentLabel::Plan, split(world, claim));
        return prop_oneof![4 => confirms, 1 => plans].boxed();
    }
    let read = |document| {
        let request = Request::GetAttachment(GetAttachmentRequest::default());
        call(world, worker, &[document], Just(request))
    };
    if claim.is_stuck() || claim.waits_for_review() {
        let resume = just(Request::Resume(ResumeRequest::default()));
        return prop_oneof![
            3 => call(world, worker, &[], wait()),
            2 => read(Document::Unread),
            1 => resume,
            3 => out_of_turn(world, worker),
        ]
        .boxed();
    }
    if claim.is_to_revise() {
        return prop_oneof![
            1 => read(Document::Unread),
            1 => call(world, worker, &[], wait()),
            6 => revision(world, worker, claim),
            5 => out_of_turn(world, worker),
        ]
        .boxed();
    }
    let onwards = next_move(world, worker, claim);
    let is_stuck_too = if world.has_another_waiting(worker) {
        12
    } else {
        0
    };
    let elsewhere: Vec<_> = (0..world.attachments.len())
        .filter(|&number| {
            let it = &world.attachments[number];
            it.task != claim.task && world.may_read(worker, it)
        })
        .collect();
    let reads = if elsewhere.is_empty() {
        onwards.clone()
    } else {
        select(elsewhere)
            .prop_map(move |number| reading(worker, number))
            .boxed()
    };
    let indirect: Vec<_> = (0..world.attachments.len())
        .filter(|&number| {
            let it = &world.attachments[number];
            world.is_of_an_indirect_dependency(worker, it)
        })
        .collect();
    let asks_too_far = if indirect.is_empty() {
        onwards.clone()
    } else {
        select(indirect)
            .prop_map(move |number| reading(worker, number))
            .boxed()
    };
    let keys: Vec<_> = claim.changes.iter().map(|it| it.key.clone()).collect();
    let declares = if keys.is_empty() {
        onwards.clone()
    } else {
        call(world, worker, &[], declaration(select(keys)))
    };
    let of_project = world.ids().filter(|&id| world.may_read_task(worker, id));
    let looks_at = select(of_project.collect::<Vec<_>>()).prop_map(move |id| {
        Step::Call(Call {
            worker,
            task: Which::Numbered(id),
            attachments: vec![],
            request: Request::GetTask(GetTaskRequest::default()),
        })
    });
    prop_oneof![
        24 => onwards,
        2 => reads,
        16 => asks_too_far,
        2 => looks_at,
        1 => declares,
        is_stuck_too => call(world, worker, &[], stuck()),
    ]
    .boxed()
}

fn reading(worker: usize, number: usize) -> Step {
    Step::Call(Call {
        worker,
        task: Which::Held,
        attachments: vec![Document::Numbered(number)],
        request: Request::GetAttachment(GetAttachmentRequest::default()),
    })
}

fn wait() -> BoxedStrategy<Request> {
    let hold = select(vec![NINE_MINUTES, 1]);
    let request = |hold_ms| {
        Request::Wait(WaitRequest {
            task_id: 0,
            hold_ms,
        })
    };
    hold.prop_map(request).boxed()
}

fn stuck() -> impl Strategy<Value = Request> {
    (0..3).prop_map(|number| {
        Request::Stuck(StuckRequest {
            task_id: 0,
            reason: format!("{} {number}", worker_words("stuck")),
        })
    })
}

fn attach_first(
    world: &World,
    worker: usize,
    label: AttachmentLabel,
    request: impl Strategy<Value = Request> + 'static,
) -> BoxedStrategy<Step> {
    if world.unused(worker, label).is_none() {
        return call(world, worker, &[], attachment(Just(label), Just(None)));
    }
    let documents = [Document::Unused(label); 3];
    call(world, worker, &documents, request)
}

fn attachment(
    label: impl Strategy<Value = AttachmentLabel> + 'static,
    change: impl Strategy<Value = Option<String>> + 'static,
) -> impl Strategy<Value = Request> {
    (label, change, 0..3).prop_map(move |(label, change, number)| {
        Request::AddAttachment(AddAttachmentRequest {
            task_id: 0,
            label: label.into(),
            text: format!("- {} {number}", worker_words("text")),
            change,
        })
    })
}

fn values(least: RiskLevel, are_plain: bool) -> BoxedStrategy<ChangeValues> {
    let plain = Just(ChangeValues {
        risk_level: least.into(),
        ..Default::default()
    });
    let areas = vec![SensitiveArea::Money, SensitiveArea::Deployment];
    let risk = vec![RiskLevel::Low, RiskLevel::Medium, RiskLevel::High];
    let any = (
        select(risk),
        subsequence(areas, 0..=1),
        option::weighted(0.2, Just(worker_words("area"))),
        option::weighted(0.2, judgement_call()),
        prop::bool::weighted(0.4),
    );
    let any = any.prop_map(
        |(risk, areas, custom, call, touches_interface)| ChangeValues {
            risk_level: risk.into(),
            sensitive_areas: areas.into_iter().map(Into::into).collect(),
            custom_sensitive_areas: custom.into_iter().collect(),
            judgement_calls: call.into_iter().collect(),
            touches_interface,
        },
    );
    let weight = if are_plain { 4 } else { 1 };
    prop_oneof![weight => plain, 1 => any].boxed()
}

fn declaration(key: impl Strategy<Value = String> + 'static) -> BoxedStrategy<Request> {
    let values = values(RiskLevel::Low, false);
    (key, values, any::<bool>())
        .prop_map(|(change, values, is_raised)| {
            Request::Declare(DeclareRequest {
                task_id: 0,
                change,
                risk_level: is_raised.then_some(values.risk_level),
                sensitive_areas: values.sensitive_areas,
                custom_sensitive_areas: values.custom_sensitive_areas,
                judgement_call: values.judgement_calls.into_iter().next(),
                touches_interface: values.touches_interface,
            })
        })
        .boxed()
}

fn judgement_call() -> impl Strategy<Value = JudgementCall> {
    let kind = select(vec![JudgementCallKind::Product, JudgementCallKind::Design]);
    kind.prop_map(move |kind| JudgementCall {
        kind: kind.into(),
        chosen: worker_words("chosen"),
        rejected: worker_words("rejected"),
    })
}

fn split(world: &World, claim: &Claim) -> BoxedStrategy<Request> {
    let new = &world.task(claim.task).unwrap().new;
    if new.kind == TaskKind::Report {
        return Just(Request::Plan(PlanRequest::default())).boxed();
    }
    let task = claim.task;
    let least = new.minimum_risk.unwrap_or(RiskLevel::Low);
    let known: Vec<_> = claim.changes.iter().map(Change::values).collect();
    let letters: Vec<_> = LETTERS
        .into_iter()
        .filter(|&letter| !claim.has_dropped(&key_on(task, letter)))
        .collect();
    if letters.is_empty() {
        return Just(Request::Plan(PlanRequest::default())).boxed();
    }
    let most = letters.len().min(3);
    let letters = subsequence(letters, 1..=most).prop_shuffle();
    let values = vec(values(least, true), LETTERS.len());
    (letters, values)
        .prop_map(move |(letters, values)| {
            let changes = letters.into_iter().zip(values).map(|(letter, values)| {
                let key = key_on(task, letter);
                let known = known.iter().find(|(known, _)| *known == key);
                let values = known.map_or(values, |(_, values)| values.clone());
                PlannedChange {
                    key,
                    values: Some(values),
                }
            });
            Request::Plan(PlanRequest {
                changes: changes.collect(),
                ..Default::default()
            })
        })
        .boxed()
}

fn build(claim: &Claim, position: usize) -> BoxedStrategy<Request> {
    let change = &claim.changes[position];
    let below = position.checked_sub(1);
    let below = below.and_then(|below| claim.changes[below].built);
    let bases = match below {
        Some((_, head)) => vec![head],
        None => vec![0, 0, 0, 1],
    };
    let is_lowest = position == 0;
    let key = change.key.clone();
    let heads = select(bases).prop_flat_map(move |base| {
        let on_it: Vec<_> = commits::built_on(base).filter(|&it| it != base).collect();
        let next = on_it.first().copied().unwrap_or(base);
        let any = if on_it.is_empty() { vec![base] } else { on_it };
        (Just(base), prop_oneof![1 => Just(next), 1 => select(any)])
    });
    (heads, any::<bool>())
        .prop_map(move |((base, head), names_base)| {
            let base = (is_lowest || names_base).then(|| commits::IDS[base].clone());
            Request::Implement(ImplementRequest {
                change: key.clone(),
                base,
                head: commits::IDS[head].clone(),
                ..Default::default()
            })
        })
        .boxed()
}

fn revision(world: &World, worker: usize, claim: &Claim) -> BoxedStrategy<Step> {
    let builds = Union::new((0..claim.changes.len()).map(|position| build(claim, position)));
    prop_oneof![
        3 => attach_first(world, worker, AttachmentLabel::Evidence, builds),
        1 => attach_first(world, worker, AttachmentLabel::Plan, split(world, claim)),
    ]
    .boxed()
}

fn check(claim: &Claim, position: usize) -> BoxedStrategy<Request> {
    let change = &claim.changes[position];
    let (key, commit) = (change.key.clone(), change.head().unwrap_or_default());
    let results = prop_oneof![
        6 => Just(ChecksResult::Pass),
        1 => Just(ChecksResult::NoneFound),
        1 => Just(ChecksResult::Fail),
    ];
    results
        .prop_map(move |result| {
            Request::Checks(ChecksRequest {
                change: key.clone(),
                commit: commit.into(),
                result: result.into(),
                ..Default::default()
            })
        })
        .boxed()
}

fn review(change: &Change) -> BoxedStrategy<Request> {
    let key = change.key.clone();
    let reviewers = change.required_reviewers();
    let results = vec![
        ReviewResult::Pass,
        ReviewResult::Pass,
        ReviewResult::Pass,
        ReviewResult::Pass,
        ReviewResult::Pass,
        ReviewResult::Changes,
    ];
    vec(select(results), reviewers.len())
        .prop_map(move |results| {
            let results = reviewers.iter().zip(results);
            let results = results.map(|(reviewer, result)| ReviewerResult {
                reviewer: (*reviewer).into(),
                result: result.into(),
                attachment_id: 0,
            });
            Request::SelfReview(SelfReviewRequest {
                change: key.clone(),
                results: results.collect(),
                ..Default::default()
            })
        })
        .boxed()
}

fn recommendation(claim: &Claim) -> BoxedStrategy<Request> {
    let changes = claim.changes.iter().enumerate();
    let changes: Vec<_> = changes
        .map(|(position, change)| {
            let is_built = claim.is_built_up_to(position);
            let commit = change.head().filter(|_| is_built);
            ChangeInVerdict {
                change: change.key.clone(),
                commit: commit.map(Into::into),
                ..Default::default()
            }
        })
        .collect();
    let has_cause = claim.has_cause();
    let causes = vec![
        Cause::CriterionNotMet,
        Cause::FindingOpen,
        Cause::RoundsExhausted,
    ];
    let said = option::weighted(0.25, (select(causes), 0..changes.len().max(1)));
    (said, prop::bool::weighted(0.35))
        .prop_map(move |(said, is_wrong)| {
            let mut changes = changes.clone();
            let is_to_open = !has_cause && said.is_none();
            let recommendation = if is_wrong == is_to_open {
                Recommendation::ReviewFirst
            } else {
                Recommendation::Open
            };
            if let Some((cause, position)) = said
                && let Some(change) = changes.get_mut(position)
            {
                change.causes = vec![cause.into()];
                change.should_be_read = true;
                if change.commit.is_some() {
                    change.files = vec![worker_words("file")];
                }
            }
            Request::Verdict(VerdictRequest {
                recommendation: recommendation.into(),
                changes,
                ..Default::default()
            })
        })
        .boxed()
}

fn pull_requests(world: &World, claim: &Claim) -> Request {
    let repository = world.task(claim.task).unwrap().new.repository;
    let start = pull_requests_of(repository.unwrap_or_default());
    let commits = claim.allowed_to_open().iter();
    let changes = commits.zip(1..).map(|((key, head), number)| OpenedChange {
        change: key.clone(),
        url: format!("{start}{}00{number}", claim.task),
        branch: format!("{key}-branch"),
        head: head.clone(),
    });
    Request::Opened(OpenedRequest {
        changes: changes.collect(),
        ..Default::default()
    })
}

fn report(worker: usize) -> BoxedStrategy<Request> {
    let has_repository = WORKERS[worker].1.is_some();
    let names_a_commit = if has_repository { 0.6 } else { 0.4 };
    let commit = option::weighted(names_a_commit, 0..commits::COUNT);
    let branch = option::of(Just(worker_words("branch")));
    (commit, branch)
        .prop_map(|(commit, branch)| {
            Request::Report(ReportRequest {
                commit: commit.map(|commit| commits::IDS[commit].clone()),
                branch,
                ..Default::default()
            })
        })
        .boxed()
}

fn next_move(world: &World, worker: usize, claim: &Claim) -> BoxedStrategy<Step> {
    let attach_first = |label, request| attach_first(world, worker, label, request);
    let is_a_report = world.task(claim.task).unwrap().new.kind == TaskKind::Report;
    if !claim.has_plan() {
        return attach_first(AttachmentLabel::Plan, split(world, claim));
    }
    if is_a_report {
        return attach_first(AttachmentLabel::Report, report(worker));
    }
    if claim.is_to_open() {
        let opens = call(world, worker, &[], Just(pull_requests(world, claim)));
        let revises = match claim.approved() {
            None => 1,
            Some(_) if claim.was_approval_dropped => 30,
            Some(_) => 4,
        };
        return prop_oneof![2 => opens, revises => revision(world, worker, claim)].boxed();
    }
    let recommend = || attach_first(AttachmentLabel::VerdictReasons, recommendation(claim));
    let revise = || attach_first(AttachmentLabel::Plan, split(world, claim));
    let revising = if claim.may_shed_a_cause() { 4 } else { 1 };
    let Some((position, due)) = claim.first_due() else {
        return prop_oneof![12 => recommend(), revising => revise()].boxed();
    };
    let reviews = || {
        let request = review(&claim.changes[position]);
        attach_first(AttachmentLabel::SelfReview, request)
    };
    let onwards = match due {
        Due::Implement => attach_first(AttachmentLabel::Evidence, build(claim, position)),
        Due::Checks => attach_first(AttachmentLabel::Checks, check(claim, position)),
        Due::SelfReview => reviews(),
    };
    let above = (position + 1..claim.changes.len()).find(|&above| !claim.is_built_up_to(above));
    let builds_above = above
        .filter(|_| due != Due::Implement)
        .map(|above| attach_first(AttachmentLabel::Evidence, build(claim, above)));
    let recommends = match due {
        Due::Implement => 0,
        _ if claim.was_approval_dropped => 20,
        _ => 1,
    };
    let opens_too_late = if claim.has_a_dropped_verdict() {
        call(world, worker, &[], Just(pull_requests(world, claim)))
    } else {
        onwards.clone()
    };
    prop_oneof![
        1 => opens_too_late,
        20 => onwards.clone(),
        6 => builds_above.unwrap_or(onwards),
        recommends => recommend(),
        if due == Due::Checks { 3 } else { 0 } => reviews(),
        revising => revise(),
    ]
    .boxed()
}

fn any_document(world: &World) -> impl Strategy<Value = Document> + Clone + use<> {
    let labels = select(LABELS.to_vec()).prop_map(Document::Unused);
    let count = world.attachments.len().max(1);
    prop_oneof![
        3 => (0..count).prop_map(Document::Numbered),
        1 => labels,
        1 => Just(Document::Nowhere),
    ]
}

fn any_task(world: &World) -> impl Strategy<Value = Which> + use<> {
    let count = i64::try_from(world.tasks.len()).unwrap();
    prop_oneof![
        3 => Just(Which::Held),
        3 => (1..=count).prop_map(Which::Numbered),
        1 => Just(Which::Numbered(NOWHERE)),
    ]
}

fn any_call(world: &World, worker: usize) -> BoxedStrategy<Step> {
    let documents = vec(any_document(world), 3);
    let named = (any_task(world), documents);
    (named, any_request(world, worker))
        .prop_map(move |((task, attachments), request)| {
            Step::Call(Call {
                worker,
                task,
                attachments,
                request,
            })
        })
        .boxed()
}

fn any_commit() -> impl Strategy<Value = String> {
    (0..=commits::COUNT).prop_map(|commit| {
        let known = commits::IDS.get(commit).cloned();
        known.unwrap_or_else(|| commits::UNKNOWN.into())
    })
}

fn any_request(world: &World, worker: usize) -> BoxedStrategy<Request> {
    let labels = [&LABELS[..], &[AttachmentLabel::Guidance]].concat();
    let label = select(labels);
    let plain = vec![
        Request::Hello(HelloRequest::default()),
        Request::NextTask(NextTaskRequest::default()),
        Request::ConfirmStart(ConfirmStartRequest::default()),
        Request::CheckIn(CheckInRequest::default()),
        Request::Resume(ResumeRequest::default()),
        Request::ListProjectTasks(ListProjectTasksRequest::default()),
    ];
    let reads = vec![
        Request::GetTask(GetTaskRequest::default()),
        Request::GetAttachment(GetAttachmentRequest::default()),
    ];
    let declare = declaration(any_key());
    prop_oneof![
        6 => select(plain),
        6 => select(reads),
        1 => wait(),
        1 => stuck(),
        2 => attachment(label, option::of(any_key())),
        2 => declare,
        7 => any_move(world, worker),
    ]
    .boxed()
}

fn any_key() -> impl Strategy<Value = String> {
    select(LETTERS.to_vec()).prop_map(|letter| key_on(0, letter))
}

fn any_move(world: &World, worker: usize) -> BoxedStrategy<Request> {
    let changes = (any_key(), values(RiskLevel::Low, false));
    let plans = vec(changes, 0..3).prop_map(|changes| {
        let changes = changes.into_iter().map(|(key, values)| PlannedChange {
            key,
            values: Some(values),
        });
        Request::Plan(PlanRequest {
            changes: changes.collect(),
            ..Default::default()
        })
    });
    let implement =
        (any_key(), option::of(any_commit()), any_commit()).prop_map(|(change, base, head)| {
            Request::Implement(ImplementRequest {
                change,
                base,
                head,
                ..Default::default()
            })
        });
    let results = vec![
        ChecksResult::Pass,
        ChecksResult::Fail,
        ChecksResult::NoneFound,
    ];
    let checks = (any_key(), any_commit(), select(results)).prop_map(|(change, commit, result)| {
        Request::Checks(ChecksRequest {
            change,
            commit,
            result: result.into(),
            ..Default::default()
        })
    });
    let reviewers = vec![Reviewer::Code, Reviewer::Security, Reviewer::Interface];
    let results = vec![
        ReviewResult::Pass,
        ReviewResult::Changes,
        ReviewResult::CouldNotRun,
    ];
    let self_review = (any_key(), vec((select(reviewers), select(results)), 1..=3)).prop_map(
        |(change, results)| {
            let results = results
                .into_iter()
                .map(|(reviewer, result)| ReviewerResult {
                    reviewer: reviewer.into(),
                    result: result.into(),
                    attachment_id: 0,
                });
            Request::SelfReview(SelfReviewRequest {
                task_id: 0,
                change,
                results: results.collect(),
            })
        },
    );
    let recommendations = vec![Recommendation::Open, Recommendation::ReviewFirst];
    let judged = (any_key(), option::of(any_commit()));
    let verdict =
        (select(recommendations), vec(judged, 1..3)).prop_map(|(recommendation, changes)| {
            let changes = changes.into_iter().map(|(change, commit)| ChangeInVerdict {
                change,
                commit,
                ..Default::default()
            });
            Request::Verdict(VerdictRequest {
                recommendation: recommendation.into(),
                changes: changes.collect(),
                ..Default::default()
            })
        });
    let commit = option::of(any_commit());
    let report = commit.prop_map(move |commit| {
        Request::Report(ReportRequest {
            commit,
            branch: Some(worker_words("branch")),
            ..Default::default()
        })
    });
    prop_oneof![
        plans,
        implement,
        checks,
        self_review,
        verdict,
        any_pull_requests(world, worker),
        report,
    ]
    .boxed()
}

fn any_pull_requests(world: &World, worker: usize) -> BoxedStrategy<Request> {
    let claim = world.latest_claim(worker);
    let own = claim.map(|claim| pull_requests(world, claim).about(claim.task, 0));
    let opened = (any_key(), any_commit(), select(REPOSITORIES.to_vec()))
        .prop_map(move |(change, head, repository)| {
            let made_up = OpenedChange {
                branch: format!("{change}-branch"),
                url: format!("https://github.com/ada/{repository}/pull/0000"),
                change,
                head,
            };
            Request::Opened(OpenedRequest {
                task_id: 0,
                changes: vec![made_up],
            })
        })
        .boxed();
    let own = own.filter(|request| *request != Request::Opened(OpenedRequest::default()));
    prop_oneof![opened.clone(), own.map_or(opened, |own| Just(own).boxed())].boxed()
}
