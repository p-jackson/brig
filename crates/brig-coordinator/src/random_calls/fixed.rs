use brig_proto::host;
use brig_proto::worker::{
    AddAttachmentRequest, AttachmentLabel, ChangeInVerdict, ChangeValues, ChecksRequest,
    ChecksResult, ConfirmStartRequest, DeclareRequest, GetAttachmentRequest, GetTaskRequest,
    ImplementRequest, JudgementCall, JudgementCallKind, NextTaskRequest, OpenedChange,
    OpenedRequest, PlanRequest, PlannedChange, Recommendation, RefusalReason, ReportRequest,
    ResumeRequest, ReviewResult, Reviewer, ReviewerResult, RiskLevel, SelfReviewRequest,
    SensitiveArea, StuckRequest, TaskKind, VerdictRequest, WaitRequest,
};
use proptest::test_runner::Config;
use proptest_state_machine::StateMachineTest;

use super::commits;
use super::coordinator::Driven;
use super::model::{
    Call, Document, Expected, HostSide, NewTask, Step, WaitEnds, Which, World, key_on,
    pull_requests_of, worker_words,
};
use super::requests::Request;

const ADA: usize = 0;
const GRACE: usize = 1;

struct Sequence {
    start: World,
    world: World,
    steps: Vec<Step>,
}

fn plain() -> ChangeValues {
    ChangeValues {
        risk_level: RiskLevel::Low.into(),
        ..Default::default()
    }
}

fn of_money() -> ChangeValues {
    ChangeValues {
        sensitive_areas: vec![SensitiveArea::Money.into()],
        ..plain()
    }
}

fn judgement_call() -> JudgementCall {
    JudgementCall {
        kind: JudgementCallKind::Design.into(),
        chosen: worker_words("chosen"),
        rejected: worker_words("rejected"),
    }
}

fn split(changes: &[(char, ChangeValues)]) -> Request {
    let changes = changes.iter().map(|(letter, values)| PlannedChange {
        key: key_on(0, *letter),
        values: Some(values.clone()),
    });
    Request::Plan(PlanRequest {
        changes: changes.collect(),
        ..Default::default()
    })
}

fn build(change: char, base: Option<usize>, head: usize) -> Request {
    Request::Implement(ImplementRequest {
        change: key_on(0, change),
        base: base.map(|base| commits::IDS[base].clone()),
        head: commits::IDS[head].clone(),
        ..Default::default()
    })
}

fn checks(change: char, commit: usize, result: ChecksResult) -> Request {
    Request::Checks(ChecksRequest {
        change: key_on(0, change),
        commit: commits::IDS[commit].clone(),
        result: result.into(),
        ..Default::default()
    })
}

fn reviews(change: char, reviewers: &[Reviewer]) -> Request {
    let results = reviewers.iter().map(|&reviewer| ReviewerResult {
        reviewer: reviewer.into(),
        result: ReviewResult::Pass.into(),
        attachment_id: 0,
    });
    Request::SelfReview(SelfReviewRequest {
        change: key_on(0, change),
        results: results.collect(),
        ..Default::default()
    })
}

fn verdict(recommendation: Recommendation, changes: &[(char, usize)]) -> Request {
    let changes = changes.iter().map(|&(change, commit)| ChangeInVerdict {
        change: key_on(0, change),
        commit: Some(commits::IDS[commit].clone()),
        ..Default::default()
    });
    Request::Verdict(VerdictRequest {
        recommendation: recommendation.into(),
        changes: changes.collect(),
        ..Default::default()
    })
}

fn opened(repository: usize, changes: &[(char, usize)]) -> Request {
    let changes = changes.iter().zip(1..).map(|(&(change, head), number)| {
        let start = pull_requests_of(repository);
        OpenedChange {
            change: key_on(0, change),
            url: format!("{start}000{number}"),
            branch: format!("{}-branch", key_on(0, change)),
            head: commits::IDS[head].clone(),
        }
    });
    Request::Opened(OpenedRequest {
        changes: changes.collect(),
        ..Default::default()
    })
}

fn label_for(request: &Request) -> Option<AttachmentLabel> {
    Some(match request {
        Request::Plan(_) => AttachmentLabel::Plan,
        Request::Implement(_) => AttachmentLabel::Evidence,
        Request::Checks(_) => AttachmentLabel::Checks,
        Request::SelfReview(_) => AttachmentLabel::SelfReview,
        Request::Verdict(_) => AttachmentLabel::VerdictReasons,
        Request::Report(_) => AttachmentLabel::Report,
        _ => return None,
    })
}

impl Sequence {
    fn on(tasks: Vec<NewTask>) -> Self {
        let world = World::new(tasks);
        Self {
            start: world.clone(),
            world,
            steps: vec![],
        }
    }

    fn on_a_pull_request() -> Self {
        Self::on(vec![pull_request()])
    }

    fn planned_as(changes: &[(char, ChangeValues)]) -> Self {
        let mut sequence = Self::on_a_pull_request();
        sequence.claims(ADA);
        sequence.does(ADA, split(changes));
        sequence
    }

    fn of_plain(letters: &[char]) -> Self {
        let changes: Vec<_> = letters.iter().map(|&letter| (letter, plain())).collect();
        Self::planned_as(&changes)
    }

    fn take(&mut self, step: Step) -> &Expected {
        self.world.take(&step);
        self.steps.push(step);
        &self.world.expected
    }

    fn calls(&mut self, worker: usize, named: &[Document], request: Request) -> &Expected {
        self.take(Step::Call(Call {
            worker,
            task: Which::Held,
            attachments: named.to_vec(),
            request,
        }))
    }

    fn reads_task(&mut self, worker: usize, id: i64) {
        let expected = self.take(Step::Call(Call {
            worker,
            task: Which::Numbered(id),
            attachments: vec![],
            request: Request::GetTask(GetTaskRequest::default()),
        }));
        assert_eq!(*expected, Expected::Answered);
    }

    fn claims(&mut self, worker: usize) {
        self.calls(worker, &[], Request::NextTask(NextTaskRequest::default()));
        let confirms = Request::ConfirmStart(ConfirmStartRequest::default());
        let expected = self.calls(worker, &[], confirms);
        assert_eq!(*expected, Expected::Answered);
    }

    fn adds(&mut self, worker: usize, label: AttachmentLabel) {
        let request = Request::AddAttachment(AddAttachmentRequest {
            label: label.into(),
            text: format!("- {}", worker_words("text")),
            ..Default::default()
        });
        let expected = self.calls(worker, &[], request);
        assert!(matches!(expected, Expected::Attachment(_)), "{expected:?}");
    }

    fn tries(&mut self, worker: usize, request: Request) -> &Expected {
        let Some(label) = label_for(&request) else {
            return self.calls(worker, &[], request);
        };
        if self.world.unused(worker, label).is_none() {
            self.adds(worker, label);
        }
        self.calls(worker, &[Document::Unused(label); 3], request)
    }

    fn does(&mut self, worker: usize, request: Request) {
        let expected = self.tries(worker, request);
        assert_eq!(*expected, Expected::Answered);
    }

    fn is_refused(&mut self, worker: usize, request: Request, reason: RefusalReason) {
        let expected = self.tries(worker, request);
        assert_eq!(*expected, Expected::Refused([reason].into()));
    }

    fn is_refused_naming(
        &mut self,
        worker: usize,
        document: Document,
        request: Request,
        reason: RefusalReason,
    ) {
        let expected = self.calls(worker, &[document; 3], request);
        assert_eq!(*expected, Expected::Refused([reason].into()));
    }

    fn is_through(&mut self, change: char, base: Option<usize>, head: usize) {
        self.does(ADA, build(change, base, head));
        self.does(ADA, checks(change, head, ChecksResult::Pass));
        self.does(ADA, reviews(change, &[Reviewer::Code]));
    }

    fn host_side(&mut self, does: HostSide, task: i64) {
        let expected = self.take(Step::HostSide(does, task));
        assert_eq!(*expected, Expected::HostSide { is_accepted: true });
    }

    fn runs(self) {
        Driven::test_sequential(Config::default(), self.start, self.steps, None);
    }
}

fn pull_request() -> NewTask {
    NewTask {
        project: 0,
        repository: Some(0),
        kind: TaskKind::PullRequest,
        priority: host::Priority::Normal,
        minimum_risk: None,
        depends_on: vec![],
    }
}

fn report_after(depends_on: &[i64]) -> NewTask {
    NewTask {
        kind: TaskKind::Report,
        depends_on: depends_on.to_vec(),
        ..pull_request()
    }
}

fn report() -> Request {
    Request::Report(ReportRequest::default())
}

fn wait() -> Request {
    Request::Wait(WaitRequest {
        task_id: 0,
        hold_ms: 540_000,
    })
}

fn stuck() -> Request {
    Request::Stuck(StuckRequest {
        task_id: 0,
        reason: worker_words("stuck"),
    })
}

#[test]
fn an_implement_made_again_may_leave_out_its_base_or_name_the_one_it_was_given() {
    let mut sequence = Sequence::of_plain(&['a', 'b']);
    sequence.does(ADA, build('a', Some(0), 1));
    for (first, again) in [(None, Some(1)), (Some(1), None)] {
        sequence.does(ADA, build('b', first, 2));
        let again = build('b', again, 2);
        let used = Document::Used(AttachmentLabel::Evidence);
        assert!(
            sequence
                .world
                .used(ADA, AttachmentLabel::Evidence)
                .is_some()
        );
        let last = sequence.world.attachments.len() - 1;
        let expected = sequence.calls(ADA, &[Document::Numbered(last)], again.clone());
        assert_eq!(*expected, Expected::Answered);
        sequence.is_refused_naming(ADA, used, again, RefusalReason::AttachmentUsed);
    }
    sequence.runs();
}

#[test]
fn no_change_above_an_unbuilt_one_moves_on_however_far_down_that_is() {
    let mut sequence = Sequence::of_plain(&['a', 'b']);
    sequence.does(ADA, build('a', Some(0), 1));
    sequence.does(ADA, build('b', None, 2));
    let changes = ['c', 'a', 'b'].map(|letter| (letter, plain()));
    sequence.does(ADA, split(&changes));
    let below = RefusalReason::ChangeBelowNotImplemented;
    sequence.is_refused(ADA, checks('b', 2, ChecksResult::Pass), below);
    sequence.is_refused(ADA, reviews('b', &[Reviewer::Code]), below);
    sequence.is_refused(ADA, build('b', None, 2), below);
    sequence.runs();
}

#[test]
fn a_change_rebuilt_above_another_is_due_again_when_it_is_the_first() {
    let mut sequence = Sequence::of_plain(&['a', 'b']);
    sequence.does(ADA, build('a', Some(0), 1));
    sequence.does(ADA, build('b', None, 2));
    sequence.does(ADA, split(&[('b', plain()), ('a', plain())]));
    sequence.does(ADA, build('a', None, 3));
    sequence.does(ADA, split(&[('a', plain()), ('b', plain())]));
    let not_built = RefusalReason::ChangeNotImplemented;
    sequence.is_refused(ADA, checks('a', 3, ChecksResult::Pass), not_built);
    sequence.runs();
}

#[test]
fn a_held_wait_ends_as_not_waiting_when_its_worker_completes_the_task() {
    let mut sequence = Sequence::on(vec![report_after(&[])]);
    sequence.claims(ADA);
    sequence.does(ADA, split(&[]));
    sequence.does(ADA, stuck());
    assert_eq!(*sequence.tries(ADA, wait()), Expected::Waits);
    sequence.does(ADA, report());
    sequence.is_refused(ADA, wait(), RefusalReason::NoTaskHeld);
    sequence.runs();
}

#[test]
fn a_review_counts_for_its_own_reviewer_only() {
    let mut sequence = Sequence::of_plain(&['a']);
    sequence.is_through('a', Some(1), 2);
    sequence.does(ADA, build('a', Some(1), 7));
    sequence.does(ADA, checks('a', 7, ChecksResult::Pass));
    let both = [Reviewer::Code, Reviewer::Security];
    let missing = RefusalReason::ReviewMissing;
    sequence.is_refused(ADA, reviews('a', &[Reviewer::Code]), missing);
    sequence.does(ADA, build('a', Some(1), 2));
    sequence.does(ADA, checks('a', 2, ChecksResult::Pass));
    sequence.calls(ADA, &[], Request::NextTask(NextTaskRequest::default()));
    sequence.does(ADA, reviews('a', &both));
    sequence.calls(ADA, &[], Request::NextTask(NextTaskRequest::default()));
    sequence.runs();
}

#[test]
fn a_move_rests_on_an_unused_attachment_of_its_own_claim() {
    let mut sequence = Sequence::on_a_pull_request();
    sequence.claims(ADA);
    sequence.adds(ADA, AttachmentLabel::Plan);
    sequence.host_side(HostSide::Releases, 1);
    sequence.claims(GRACE);
    let plan = split(&[('a', plain())]);
    let of_another = Document::OfAnotherClaim(AttachmentLabel::Plan);
    let reason = RefusalReason::AttachmentOfAnotherClaim;
    sequence.is_refused_naming(GRACE, of_another, plan.clone(), reason);
    sequence.does(GRACE, plan.clone());
    let used = Document::Used(AttachmentLabel::Plan);
    let again = split(&[('a', plain()), ('b', plain())]);
    sequence.is_refused_naming(GRACE, used, again, RefusalReason::AttachmentUsed);
    sequence.runs();
}

#[test]
fn pull_requests_are_those_the_verdict_named() {
    let mut sequence = Sequence::of_plain(&['a', 'b']);
    sequence.is_through('a', Some(0), 1);
    sequence.is_through('b', None, 2);
    let both = [('a', 1), ('b', 2)];
    sequence.does(ADA, verdict(Recommendation::Open, &both));
    for (opened, reason) in [
        (opened(1, &both), RefusalReason::PullRequestElsewhere),
        (
            opened(0, &[('a', 1), ('b', 3)]),
            RefusalReason::HeadNotJudged,
        ),
        (opened(0, &both[..1]), RefusalReason::ChangeNotOpened),
    ] {
        sequence.is_refused(ADA, opened, reason);
    }
    sequence.does(ADA, opened(0, &both));
    sequence.runs();
}

#[test]
fn a_task_sent_back_takes_a_plan_or_an_implement_first_and_is_never_opened_unseen() {
    let mut sequence = Sequence::planned_as(&[('a', of_money())]);
    let both = [Reviewer::Code, Reviewer::Security];
    sequence.does(ADA, build('a', Some(0), 1));
    sequence.does(ADA, checks('a', 1, ChecksResult::Pass));
    sequence.does(ADA, reviews('a', &both));
    let review_first = verdict(Recommendation::ReviewFirst, &[('a', 1)]);
    sequence.does(ADA, review_first.clone());
    sequence.host_side(HostSide::SendsBack, 1);
    for request in [
        checks('a', 1, ChecksResult::Pass),
        reviews('a', &both),
        review_first,
    ] {
        sequence.is_refused(ADA, request, RefusalReason::SentBack);
    }
    sequence.does(ADA, build('a', Some(0), 1));
    sequence.runs();
}

#[test]
fn an_approved_task_takes_its_pull_requests_and_no_check_review_or_other_verdict() {
    let mut sequence = Sequence::of_plain(&['a']);
    sequence.does(ADA, build('a', Some(0), 1));
    let review_first = verdict(Recommendation::ReviewFirst, &[('a', 1)]);
    sequence.does(ADA, review_first.clone());
    sequence.does(ADA, stuck());
    let expected = sequence.calls(ADA, &[], wait());
    assert_eq!(*expected, Expected::Waits);
    sequence.host_side(HostSide::Approves, 1);
    assert_eq!(sequence.world.ended, [(ADA, vec![WaitEnds::Approved])]);
    let again = sequence.take(Step::MakesItsLastMoveAgain(ADA));
    assert_eq!(*again, Expected::Answered);
    for request in [
        checks('a', 1, ChecksResult::Pass),
        reviews('a', &[Reviewer::Code]),
        verdict(Recommendation::ReviewFirst, &[('a', 1)]),
    ] {
        let expected = sequence.tries(ADA, request);
        let Expected::Refused(reasons) = expected else {
            panic!("{expected:?}");
        };
        assert!(reasons.contains(&RefusalReason::VerdictAccepted));
    }
    for does in [HostSide::Approves, HostSide::SendsBack, HostSide::Rejects] {
        let expected = sequence.take(Step::HostSide(does, 1));
        assert_eq!(*expected, Expected::HostSide { is_accepted: false });
    }
    let other_commit = opened(0, &[('a', 2)]);
    sequence.is_refused(ADA, other_commit, RefusalReason::HeadNotJudged);
    sequence.does(ADA, stuck());
    let expected = sequence.calls(ADA, &[], wait());
    assert_eq!(*expected, Expected::Waits);
    sequence.does(ADA, Request::Resume(ResumeRequest::default()));
    sequence.does(ADA, opened(0, &[('a', 1)]));
    sequence.runs();
}

#[test]
fn a_move_that_drops_an_approval_ends_what_it_allowed_and_marks_the_claim() {
    for drops in [
        build('a', Some(0), 2),
        build('a', Some(0), 1),
        split(&[('a', plain())]),
    ] {
        let head = if drops == build('a', Some(0), 2) {
            2
        } else {
            1
        };
        let mut sequence = Sequence::of_plain(&['a']);
        sequence.does(ADA, build('a', Some(0), 1));
        sequence.does(ADA, verdict(Recommendation::ReviewFirst, &[('a', 1)]));
        sequence.host_side(HostSide::Approves, 1);
        let on_nothing = build('a', Some(9), 1);
        sequence.is_refused(ADA, on_nothing, RefusalReason::BaseNotAnAncestor);
        sequence.calls(ADA, &[], Request::NextTask(NextTaskRequest::default()));
        assert!(sequence.world.held_claim(ADA).unwrap().approved().is_some());

        sequence.does(ADA, drops);
        let pull_requests = opened(0, &[('a', 1)]);
        let too_late = RefusalReason::MoveOutOfOrder;
        sequence.is_refused(ADA, pull_requests.clone(), too_late);
        let again = sequence.take(Step::MakesItsLastMoveAgain(ADA));
        assert_eq!(*again, Expected::Answered);
        sequence.is_refused(ADA, pull_requests.clone(), too_late);
        sequence.calls(ADA, &[], Request::NextTask(NextTaskRequest::default()));
        let expected = sequence.calls(ADA, &[], wait());
        assert_eq!(
            *expected,
            Expected::StopsWaiting(vec![WaitEnds::NotWaiting])
        );

        sequence.does(ADA, checks('a', head, ChecksResult::Pass));
        sequence.does(ADA, reviews('a', &[Reviewer::Code]));
        sequence.is_refused(ADA, pull_requests, too_late);
        let open = verdict(Recommendation::Open, &[('a', head)]);
        sequence.is_refused(ADA, open, RefusalReason::CauseForReview);
        let review_first = verdict(Recommendation::ReviewFirst, &[('a', head)]);
        sequence.does(ADA, review_first);
        sequence.is_refused(ADA, opened(0, &[('a', head)]), too_late);
        sequence.runs();
    }
}

#[test]
fn a_dropped_approval_is_a_cause_through_a_send_back_and_another_approval() {
    let mut sequence = Sequence::of_plain(&['a']);
    sequence.does(ADA, build('a', Some(0), 1));
    sequence.does(ADA, verdict(Recommendation::ReviewFirst, &[('a', 1)]));
    sequence.host_side(HostSide::Approves, 1);
    sequence.is_through('a', Some(0), 2);
    let cause = RefusalReason::CauseForReview;
    sequence.is_refused(ADA, verdict(Recommendation::Open, &[('a', 2)]), cause);
    sequence.does(ADA, verdict(Recommendation::ReviewFirst, &[('a', 2)]));
    sequence.host_side(HostSide::Approves, 1);
    let before = opened(0, &[('a', 1)]);
    sequence.is_refused(ADA, before, RefusalReason::HeadNotJudged);
    sequence.is_through('a', Some(0), 1);
    sequence.is_refused(ADA, verdict(Recommendation::Open, &[('a', 1)]), cause);
    sequence.does(ADA, verdict(Recommendation::ReviewFirst, &[('a', 1)]));
    sequence.host_side(HostSide::SendsBack, 1);
    sequence.is_through('a', Some(0), 2);
    sequence.is_refused(ADA, verdict(Recommendation::Open, &[('a', 2)]), cause);
    sequence.does(ADA, verdict(Recommendation::ReviewFirst, &[('a', 2)]));
    sequence.host_side(HostSide::Approves, 1);
    sequence.does(ADA, opened(0, &[('a', 2)]));
    sequence.runs();
}

#[test]
fn a_dropped_verdict_to_open_marks_nothing() {
    let mut sequence = Sequence::of_plain(&['a']);
    sequence.is_through('a', Some(0), 1);
    sequence.does(ADA, verdict(Recommendation::Open, &[('a', 1)]));
    sequence.does(ADA, build('a', Some(0), 2));
    let too_late = RefusalReason::MoveOutOfOrder;
    sequence.is_refused(ADA, opened(0, &[('a', 1)]), too_late);
    sequence.does(ADA, checks('a', 2, ChecksResult::Pass));
    sequence.does(ADA, reviews('a', &[Reviewer::Code]));
    let no_cause = RefusalReason::NoCauseForReview;
    let review_first = verdict(Recommendation::ReviewFirst, &[('a', 2)]);
    sequence.is_refused(ADA, review_first, no_cause);
    sequence.does(ADA, verdict(Recommendation::Open, &[('a', 2)]));
    sequence.does(ADA, opened(0, &[('a', 2)]));
    sequence.runs();
}

#[test]
fn a_release_takes_the_mark_of_a_dropped_approval_with_it() {
    let mut sequence = Sequence::of_plain(&['a']);
    sequence.does(ADA, build('a', Some(0), 1));
    sequence.does(ADA, verdict(Recommendation::ReviewFirst, &[('a', 1)]));
    sequence.host_side(HostSide::Approves, 1);
    sequence.does(ADA, build('a', Some(0), 2));
    sequence.host_side(HostSide::Releases, 1);
    sequence.claims(ADA);
    sequence.does(ADA, split(&[('a', plain())]));
    sequence.is_through('a', Some(0), 1);
    sequence.does(ADA, verdict(Recommendation::Open, &[('a', 1)]));
    sequence.does(ADA, opened(0, &[('a', 1)]));
    sequence.runs();
}

#[test]
fn a_verdict_that_names_an_unbuilt_change_is_approved_once_that_one_is_dropped() {
    let mut sequence = Sequence::of_plain(&['a', 'b']);
    sequence.does(ADA, build('a', Some(0), 1));
    let mut unbuilt = verdict(Recommendation::ReviewFirst, &[('a', 1), ('b', 1)]);
    if let Request::Verdict(unbuilt) = &mut unbuilt {
        unbuilt.changes[1].commit = None;
    }
    sequence.does(ADA, unbuilt);
    let expected = sequence.take(Step::HostSide(HostSide::Approves, 1));
    assert_eq!(*expected, Expected::HostSide { is_accepted: false });
    sequence.host_side(HostSide::SendsBack, 1);
    sequence.does(ADA, split(&[('a', plain())]));
    sequence.does(ADA, verdict(Recommendation::ReviewFirst, &[('a', 1)]));
    sequence.host_side(HostSide::Approves, 1);
    let both = opened(0, &[('a', 1), ('b', 2)]);
    sequence.is_refused(ADA, both, RefusalReason::NoSuchChange);
    sequence.does(ADA, opened(0, &[('a', 1)]));
    sequence.runs();
}

#[test]
fn that_a_task_was_sent_back_is_itself_a_cause() {
    let mut sequence = Sequence::of_plain(&['a']);
    sequence.does(ADA, build('a', Some(0), 1));
    sequence.does(ADA, verdict(Recommendation::ReviewFirst, &[('a', 1)]));
    sequence.host_side(HostSide::SendsBack, 1);
    sequence.is_through('a', Some(0), 1);
    let open = verdict(Recommendation::Open, &[('a', 1)]);
    sequence.is_refused(ADA, open, RefusalReason::CauseForReview);
    sequence.does(ADA, verdict(Recommendation::ReviewFirst, &[('a', 1)]));
    sequence.runs();
}

#[test]
fn a_verdict_and_a_checks_move_name_the_head_a_change_has_now() {
    let mut sequence = Sequence::of_plain(&['a']);
    sequence.is_through('a', Some(0), 1);
    sequence.does(ADA, build('a', Some(0), 2));
    let stale = RefusalReason::CommitNotTheHead;
    sequence.is_refused(ADA, checks('a', 1, ChecksResult::Pass), stale);
    sequence.does(ADA, checks('a', 2, ChecksResult::Pass));
    let cause = RefusalReason::CauseForReview;
    sequence.is_refused(ADA, verdict(Recommendation::Open, &[('a', 2)]), cause);
    sequence.does(ADA, reviews('a', &[Reviewer::Code]));
    sequence.is_refused(ADA, verdict(Recommendation::Open, &[('a', 1)]), stale);
    sequence.runs();
}

#[test]
fn a_later_plan_takes_nothing_away_and_brings_no_dropped_key_back() {
    let declared = ChangeValues {
        risk_level: RiskLevel::Medium.into(),
        touches_interface: true,
        ..of_money()
    };
    let mut sequence = Sequence::planned_as(&[('a', declared.clone()), ('b', plain())]);
    sequence.does(ADA, split(&[('a', declared.clone())]));
    let lowered = ChangeValues {
        risk_level: RiskLevel::Low.into(),
        ..declared.clone()
    };
    let no_area = ChangeValues {
        sensitive_areas: vec![],
        ..declared.clone()
    };
    let no_interface = ChangeValues {
        touches_interface: false,
        ..declared.clone()
    };
    for (values, reason) in [
        (lowered, RefusalReason::RiskLowered),
        (no_area, RefusalReason::ValueLeftOut),
        (no_interface, RefusalReason::ValueLeftOut),
    ] {
        sequence.is_refused(ADA, split(&[('a', values)]), reason);
    }
    let brings_back = split(&[('a', declared), ('b', plain())]);
    sequence.is_refused(ADA, brings_back, RefusalReason::ChangeDropped);
    sequence.runs();
}

#[test]
fn a_change_whose_base_moved_is_due_again() {
    let mut sequence = Sequence::of_plain(&['a', 'b']);
    sequence.does(ADA, build('a', Some(0), 1));
    sequence.does(ADA, build('b', None, 3));
    sequence.does(ADA, build('a', Some(0), 2));
    let not_built = RefusalReason::ChangeNotImplemented;
    sequence.is_refused(ADA, checks('b', 3, ChecksResult::Pass), not_built);
    let elsewhere = RefusalReason::BaseNotTheHeadBelow;
    sequence.is_refused(ADA, build('b', Some(1), 3), elsewhere);
    sequence.does(ADA, build('b', None, 3));
    sequence.runs();
}

#[test]
fn a_self_review_is_not_a_repeat_once_a_declare_made_it_due() {
    let mut sequence = Sequence::of_plain(&['a']);
    sequence.does(ADA, build('a', Some(0), 1));
    sequence.does(ADA, checks('a', 1, ChecksResult::Fail));
    let review = reviews('a', &[Reviewer::Code]);
    let not_passed = RefusalReason::ChecksNotPassed;
    sequence.is_refused(ADA, review.clone(), not_passed);
    sequence.does(ADA, checks('a', 1, ChecksResult::Pass));
    sequence.does(ADA, review);
    let interface = Request::Declare(DeclareRequest {
        change: key_on(0, 'a'),
        touches_interface: true,
        ..Default::default()
    });
    sequence.does(ADA, interface);
    let expected = sequence.take(Step::MakesItsLastMoveAgain(ADA));
    let reasons = [RefusalReason::ReviewMissing, RefusalReason::AttachmentUsed];
    assert_eq!(*expected, Expected::Refused(reasons.into()));
    sequence.runs();
}

#[test]
fn what_a_worker_wrote_on_an_indirect_dependency_is_not_read() {
    let tasks = vec![report_after(&[]), report_after(&[1]), report_after(&[2])];
    let mut sequence = Sequence::on(tasks);
    for _ in 0..2 {
        sequence.claims(ADA);
        sequence.does(ADA, split(&[]));
        sequence.does(ADA, report());
    }
    sequence.host_side(HostSide::Guides, 3);
    sequence.claims(ADA);
    let numbers = 0..sequence.world.attachments.len();
    for number in numbers {
        let task = sequence.world.attachments[number].task;
        let reads = Request::GetAttachment(GetAttachmentRequest::default());
        let expected = sequence.calls(ADA, &[Document::Numbered(number)], reads);
        let not_allowed = Expected::Refused([RefusalReason::NotAllowed].into());
        let is_direct = task != 1;
        assert_eq!(*expected == not_allowed, !is_direct, "{expected:?}");
    }
    for id in 1..=3 {
        sequence.reads_task(ADA, id);
    }
    sequence.runs();
}

#[test]
fn a_judgement_call_a_later_plan_leaves_out_is_still_a_cause() {
    let declared = ChangeValues {
        judgement_calls: vec![judgement_call()],
        ..plain()
    };
    let mut sequence = Sequence::planned_as(&[('a', declared)]);
    sequence.does(ADA, split(&[('a', plain())]));
    sequence.is_through('a', Some(0), 1);
    let open = verdict(Recommendation::Open, &[('a', 1)]);
    sequence.is_refused(ADA, open, RefusalReason::CauseForReview);
    sequence.runs();
}

#[test]
fn a_dropped_change_leaves_its_causes_and_keeps_its_commits() {
    let mut sequence = Sequence::planned_as(&[('b', of_money()), ('a', plain())]);
    sequence.does(ADA, build('b', Some(0), 1));
    sequence.does(ADA, build('a', None, 2));
    sequence.does(ADA, split(&[('a', plain())]));
    let hides = RefusalReason::BaseHoldsAnotherChange;
    sequence.is_refused(ADA, build('a', Some(1), 2), hides);
    sequence.is_through('a', Some(0), 2);
    let open = verdict(Recommendation::Open, &[('a', 2)]);
    sequence.is_refused(ADA, open, RefusalReason::CauseForReview);
    sequence.runs();
}

#[test]
fn no_change_is_below_the_minimum_risk_of_its_task() {
    let mut sequence = Sequence::on(vec![NewTask {
        minimum_risk: Some(RiskLevel::Medium),
        ..pull_request()
    }]);
    sequence.claims(ADA);
    let below = RefusalReason::RiskBelowMinimum;
    sequence.is_refused(ADA, split(&[('a', plain())]), below);
    sequence.runs();
}

#[test]
fn a_change_with_the_same_key_on_another_task_is_left_alone() {
    let mut sequence = Sequence::on(vec![pull_request(), pull_request(), pull_request()]);
    for (worker, head) in [(ADA, 1), (GRACE, 2)] {
        sequence.claims(worker);
        sequence.does(worker, split(&[('d', plain())]));
        sequence.does(worker, build('d', Some(0), head));
    }
    for worker in [ADA, GRACE] {
        let raises = Request::Declare(DeclareRequest {
            change: key_on(0, 'd'),
            risk_level: Some(RiskLevel::High.into()),
            ..Default::default()
        });
        sequence.does(worker, raises);
    }
    sequence.does(ADA, checks('d', 1, ChecksResult::Pass));
    let both = [Reviewer::Code, Reviewer::Security];
    sequence.does(ADA, reviews('d', &both));
    sequence.does(ADA, split(&[('a', plain())]));
    sequence.is_through('a', Some(0), 1);
    sequence.runs();
}

#[test]
fn completing_a_task_tidies_up_no_other() {
    let mut sequence = Sequence::on(vec![pull_request(), pull_request()]);
    for worker in [GRACE, ADA] {
        sequence.claims(worker);
        sequence.does(worker, split(&[('d', plain())]));
    }
    sequence.does(GRACE, build('d', Some(0), 2));
    sequence.is_through('d', Some(0), 1);
    sequence.does(ADA, verdict(Recommendation::Open, &[('d', 1)]));
    sequence.does(ADA, opened(0, &[('d', 1)]));
    sequence.runs();
}

#[test]
fn a_wait_ends_no_other_workers_wait() {
    let mut sequence = Sequence::on(vec![pull_request(), pull_request()]);
    for worker in [ADA, GRACE] {
        sequence.claims(worker);
        sequence.does(worker, stuck());
        assert_eq!(*sequence.tries(worker, wait()), Expected::Waits);
    }
    assert_eq!(*sequence.tries(ADA, wait()), Expected::Waits);
    sequence.runs();
}
