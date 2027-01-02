use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use brig_proto::host;
use brig_proto::worker::{
    AddAttachmentRequest, AttachmentLabel, Cause, ChangeInVerdict, ChangeValues, ChecksRequest,
    ChecksResult, ClaimEnd, DeclareRequest, HelloRequest, ImplementRequest, OpenedRequest,
    PlanRequest, PullRequest, Recommendation, RefusalReason, ReportRequest, ReviewResult, Reviewer,
    ReviewerResult, RiskLevel, SelfReviewRequest, TaskKind, TaskState, VerdictRequest,
};

use super::commits::{self, Diff};
use super::requests::{NOWHERE, Request};

pub const PROJECTS: [&str; 2] = ["web", "api"];
pub const REPOSITORIES: [&str; 2] = ["brig", "tools"];
pub const WORKERS: [(&str, Option<usize>); 5] = [
    ("ada", Some(0)),
    ("grace", Some(0)),
    ("lin", Some(1)),
    ("edsger", None),
    ("kay", Some(0)),
];
pub const PENDING: usize = 4;
const ON_EVERY_TASK: char = 'd';
const ORIGIN: usize = 0;
const MOST_CHANGES_OF_A_CLAIM: usize = 48;

#[derive(Debug, Clone)]
pub enum Step {
    Call(Call),
    MakesItsLastMoveAgain(usize),
    HostSide(HostSide, i64),
}

#[derive(Debug, Clone)]
pub struct Call {
    pub worker: usize,
    pub task: Which,
    pub attachments: Vec<Document>,
    pub request: Request,
}

#[derive(Debug, Clone, Copy)]
pub enum Which {
    Held,
    Numbered(i64),
}

#[derive(Debug, Clone, Copy)]
pub enum Document {
    Unused(AttachmentLabel),
    Used(AttachmentLabel),
    OfAnotherClaim(AttachmentLabel),
    Unread,
    Numbered(usize),
    Nowhere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostSide {
    Approves,
    SendsBack,
    Rejects,
    Releases,
    Cancels,
    Guides,
}

#[derive(Debug, Clone)]
pub struct NewTask {
    pub project: usize,
    pub repository: Option<usize>,
    pub kind: TaskKind,
    pub priority: host::Priority,
    pub minimum_risk: Option<RiskLevel>,
    pub depends_on: Vec<i64>,
}

#[derive(Clone)]
pub struct Task {
    pub new: NewTask,
    pub is_complete: bool,
    pub is_cancelled: bool,
    pub is_rejected: bool,
    pub pull_requests: Vec<PullRequest>,
    pub report: Option<Report>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub attachment: i64,
    pub commit: Option<String>,
    pub branch: Option<String>,
}

#[derive(Clone, Default)]
pub struct Worker {
    pub claim: Option<usize>,
    has_asked_since: bool,
    waits: Option<Waiting>,
}

#[derive(Clone)]
struct Waiting {
    is_brief: bool,
}

#[derive(Clone)]
pub struct Claim {
    pub task: i64,
    pub worker: usize,
    is_confirmed: bool,
    pub end: Option<End>,
    stuck: Option<String>,
    has_plan: bool,
    pub changes: Vec<Change>,
    dropped: Vec<Change>,
    keys: usize,
    built_as_lowest: Option<String>,
    builds: Vec<Build>,
    starts: BTreeSet<usize>,
    pub last_move: Option<Request>,
    pub verdict: Option<Verdict>,
    pub sent_back: Option<SentBack>,
    pub was_approval_dropped: bool,
    dropped_verdict: Option<Verdict>,
    read: BTreeSet<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Completed,
    Lost(ClaimEnd),
}

#[derive(Clone)]
struct Build {
    change: String,
    base: usize,
    head: usize,
}

#[derive(Clone)]
pub struct Change {
    pub key: String,
    values: Values,
    pub built: Option<(usize, usize)>,
    checks: Option<(usize, bool)>,
    reviews: BTreeMap<Reviewer, Review>,
    is_watched: bool,
}

#[derive(Clone)]
struct Review {
    of: Diff,
    values: Reviewed,
    result: ReviewResult,
}

type Reviewed = (i32, BTreeSet<String>, bool);

#[derive(Clone, Default, PartialEq)]
struct Values {
    risk: i32,
    areas: BTreeSet<String>,
    judgement_calls: BTreeSet<String>,
    touches_interface: bool,
}

#[derive(Clone)]
pub struct Verdict {
    pub id: i64,
    pub is_to_open: bool,
    pub is_approved: bool,
    is_all_built: bool,
    pub commits: Vec<(String, String)>,
}

#[derive(Clone)]
pub struct SentBack {
    pub feedback: i64,
    pub is_taken_up: bool,
}

#[derive(Clone)]
pub struct Attachment {
    pub id: i64,
    pub task: i64,
    pub claim: Option<usize>,
    pub label: AttachmentLabel,
    pub change: Option<String>,
    pub text: String,
    is_named: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expected {
    Answered,
    Holds { task: i64, is_newly_claimed: bool },
    HoldsNothing,
    Attachment(i64),
    Waits,
    StopsWaiting(Vec<WaitEnds>),
    Lost,
    Refused(BTreeSet<RefusalReason>),
    HostSide { is_accepted: bool },
}

impl Expected {
    pub fn is_accepted(&self) -> bool {
        !matches!(self, Self::Lost | Self::Refused(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitEnds {
    NothingYet,
    NotWaiting,
    Attachment(i64),
    SentBack(i64),
    Approved,
    Lost,
}

#[derive(Clone)]
pub struct World {
    pub tasks: Vec<Task>,
    pub workers: Vec<Worker>,
    pub claims: Vec<Claim>,
    pub attachments: Vec<Attachment>,
    moves: i64,
    texts: usize,
    pub expected: Expected,
    pub request: Option<Request>,
    pub timed_out: Vec<usize>,
    pub ended: Vec<(usize, Vec<WaitEnds>)>,
    pub reached: BTreeMap<&'static str, usize>,
}

impl fmt::Debug for World {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tasks = self.tasks.iter().map(|task| &task.new);
        formatter.debug_list().entries(tasks).finish()
    }
}

fn values_of(sent: &ChangeValues) -> Values {
    let fixed = sent.sensitive_areas.iter().map(ToString::to_string);
    let custom = sent.custom_sensitive_areas.iter().cloned();
    let calls = sent.judgement_calls.iter();
    Values {
        risk: sent.risk_level,
        areas: fixed.chain(custom).collect(),
        judgement_calls: calls.map(|call| format!("{call:?}")).collect(),
        touches_interface: sent.touches_interface,
    }
}

impl Values {
    fn sent(&self) -> ChangeValues {
        let (fixed, custom): (Vec<_>, Vec<_>) = self
            .areas
            .iter()
            .cloned()
            .partition(|area| area.parse::<i32>().is_ok());
        ChangeValues {
            risk_level: self.risk,
            sensitive_areas: fixed.iter().flat_map(|area| area.parse()).collect(),
            custom_sensitive_areas: custom,
            judgement_calls: vec![],
            touches_interface: self.touches_interface,
        }
    }

    fn add(&mut self, more: Self) {
        self.risk = self.risk.max(more.risk);
        self.areas.extend(more.areas);
        self.judgement_calls.extend(more.judgement_calls);
        self.touches_interface |= more.touches_interface;
    }

    fn reviewed(&self) -> Reviewed {
        (self.risk, self.areas.clone(), self.touches_interface)
    }

    fn are_a_cause(&self) -> bool {
        self.risk == RiskLevel::High as i32
            || !self.areas.is_empty()
            || !self.judgement_calls.is_empty()
    }
}

impl Change {
    fn new(key: &str, values: Values) -> Self {
        Self {
            key: key.into(),
            values,
            built: None,
            checks: None,
            reviews: BTreeMap::new(),
            is_watched: false,
        }
    }

    pub fn values(&self) -> (String, ChangeValues) {
        (self.key.clone(), self.values.sent())
    }

    pub fn head(&self) -> Option<&'static str> {
        self.built.map(|(_, head)| &*commits::IDS[head])
    }

    fn is_a_cause(&self) -> bool {
        self.values.are_a_cause() || self.is_watched
    }

    pub fn required_reviewers(&self) -> Vec<Reviewer> {
        let is_risky = self.values.risk >= RiskLevel::Medium as i32;
        let needs_security = is_risky || !self.values.areas.is_empty() || self.is_watched;
        let mut reviewers = vec![Reviewer::Code];
        reviewers.extend(needs_security.then_some(Reviewer::Security));
        reviewers.extend(self.values.touches_interface.then_some(Reviewer::Interface));
        reviewers
    }

    fn has_passed_checks(&self) -> bool {
        self.built
            .is_some_and(|(_, head)| self.checks == Some((head, true)))
    }

    fn has_current_review(&self, reviewer: Reviewer) -> bool {
        let review = self.reviews.get(&reviewer).zip(self.built);
        review.is_some_and(|(review, (base, head))| {
            review.of == commits::diff(base, head) && review.values == self.values.reviewed()
        })
    }

    fn has_passed_review(&self) -> bool {
        let mut required = self.required_reviewers().into_iter();
        required.all(|reviewer| {
            self.has_current_review(reviewer)
                && self.reviews[&reviewer].result != ReviewResult::Changes
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    Implement,
    Checks,
    SelfReview,
}

impl Claim {
    fn new(worker: usize, task: i64) -> Self {
        Self {
            task,
            worker,
            is_confirmed: false,
            end: None,
            stuck: None,
            has_plan: false,
            changes: vec![],
            dropped: vec![],
            keys: 0,
            built_as_lowest: None,
            builds: vec![],
            starts: [ORIGIN].into(),
            last_move: None,
            verdict: None,
            sent_back: None,
            was_approval_dropped: false,
            dropped_verdict: None,
            read: BTreeSet::new(),
        }
    }

    pub fn is_confirmed(&self) -> bool {
        self.is_confirmed
    }

    pub fn is_stuck(&self) -> bool {
        self.stuck.is_some()
    }

    pub fn has_plan(&self) -> bool {
        self.has_plan
    }

    pub fn may_shed_a_cause(&self) -> bool {
        self.dropped.is_empty() && self.changes.iter().any(Change::is_a_cause)
    }

    fn has_only_dropped_causes(&self) -> bool {
        let is_a_cause_now =
            self.is_base_unchecked() || self.changes.iter().any(Change::is_a_cause);
        let has_a_mark = self.sent_back.is_some() || self.was_approval_dropped;
        self.has_cause() && !has_a_mark && !is_a_cause_now
    }

    pub fn has_dropped(&self, key: &str) -> bool {
        self.dropped.iter().any(|change| change.key == key)
    }

    pub fn waits_for_review(&self) -> bool {
        self.verdict.as_ref().is_some_and(|it| !it.is_to_open)
    }

    pub fn is_to_open(&self) -> bool {
        self.verdict.as_ref().is_some_and(|it| it.is_to_open)
    }

    pub fn approved(&self) -> Option<&[(String, String)]> {
        let verdict = self.verdict.as_ref().filter(|it| it.is_approved);
        verdict.map(|it| &it.commits[..])
    }

    pub fn has_a_dropped_verdict(&self) -> bool {
        self.dropped_verdict.is_some()
    }

    pub fn allowed_to_open(&self) -> &[(String, String)] {
        let verdict = self.verdict.as_ref().or(self.dropped_verdict.as_ref());
        verdict.map_or(&[], |verdict| &verdict.commits)
    }

    pub fn may_be_approved(&self) -> bool {
        let verdict = self.verdict.as_ref();
        self.waits_for_review() && verdict.is_some_and(|it| it.is_all_built)
    }

    pub fn is_to_revise(&self) -> bool {
        self.sent_back.as_ref().is_some_and(|it| !it.is_taken_up)
    }

    fn position(&self, key: &str) -> Option<usize> {
        self.changes.iter().position(|change| change.key == key)
    }

    fn is_current(&self, position: usize) -> bool {
        let change = &self.changes[position];
        change.built.is_some_and(|(base, _)| {
            if position == 0 {
                self.built_as_lowest.as_ref() == Some(&change.key)
            } else {
                self.changes[position - 1].built.map(|(_, head)| head) == Some(base)
            }
        })
    }

    fn is_above_an_unbuilt_one(&self, position: usize) -> bool {
        self.changes[..position].iter().any(|it| it.built.is_none())
    }

    pub fn repeats(&self, request: &Request) -> bool {
        self.last_move.as_ref().is_some_and(|last| {
            let mut last = last.clone();
            if let (Request::Implement(last), Request::Implement(it)) = (&mut last, request) {
                let built = self.builds.last().unwrap();
                last.base = it.base.is_some().then(|| commits::IDS[built.base].clone());
            }
            last.in_one_order() == request.clone().in_one_order()
        })
    }

    pub fn earlier_heads(&self, key: &str) -> impl Iterator<Item = usize> {
        let builds = self.builds.iter().filter(move |it| it.change == key);
        builds.map(|it| it.head)
    }

    pub fn dropped_keys(&self) -> impl Iterator<Item = &String> {
        self.dropped.iter().map(|change| &change.key)
    }

    pub fn is_built_up_to(&self, position: usize) -> bool {
        (0..=position).all(|below| self.is_current(below))
    }

    pub fn due(&self, position: usize) -> Option<Due> {
        let change = &self.changes[position];
        if !self.is_current(position) {
            Some(Due::Implement)
        } else if !change.has_passed_checks() {
            Some(Due::Checks)
        } else {
            (!change.has_passed_review()).then_some(Due::SelfReview)
        }
    }

    pub fn first_due(&self) -> Option<(usize, Due)> {
        (0..self.changes.len()).find_map(|position| Some((position, self.due(position)?)))
    }

    pub fn has_cause(&self) -> bool {
        self.sent_back.is_some()
            || self.was_approval_dropped
            || self.first_due().is_some()
            || self.is_base_unchecked()
            || self
                .changes
                .iter()
                .chain(&self.dropped)
                .any(Change::is_a_cause)
    }

    fn is_base_unchecked(&self) -> bool {
        let lowest = self.changes.first().filter(|_| self.is_current(0));
        let base = lowest.and_then(|it| it.built).map(|(base, _)| base);
        base.is_some_and(|base| !self.starts.contains(&base))
    }

    fn holds_an_earlier_build(&self, base: usize, change: &str) -> bool {
        let own = self.builds.iter().filter(|it| it.change == change);
        let mut own = own.filter(|it| it.head != it.base);
        let holds_its_own = own
            .any(|it| commits::is_built_on(base, it.head) && !commits::is_built_on(it.base, base));
        let is_checked = self.starts.contains(&base);
        !is_checked && (holds_its_own || self.holds_another_change(base, change))
    }

    fn holds_another_change(&self, base: usize, change: &str) -> bool {
        let last_base_of = |change: &str| {
            let mut newest_first = self.builds.iter().rev();
            newest_first.find(|it| it.change == change).unwrap().base
        };
        let others = self.builds.iter().filter(|it| it.change != change);
        let mut held = others.flat_map(|build| {
            let last_base = last_base_of(&build.change);
            commits::between(build.base, build.head)
                .filter(move |&commit| !commits::is_built_on(last_base, commit))
        });
        held.any(|commit| commits::is_built_on(base, commit))
    }
}

fn is_the_same_again(claim: &Claim, request: &Request) -> bool {
    match request {
        Request::SelfReview(it) => {
            let change = &claim.changes[claim.position(&it.change).unwrap()];
            let mut given = it.results.iter().map(ReviewerResult::reviewer);
            given.all(|reviewer| change.has_current_review(reviewer))
        }
        Request::Verdict(_) => claim.verdict.is_some(),
        _ => true,
    }
}

fn refused_for<const N: usize>(
    rules: [(bool, RefusalReason); N],
) -> impl Iterator<Item = RefusalReason> {
    let broken = rules.into_iter().filter(|(is_broken, _)| *is_broken);
    broken.map(|(_, reason)| reason)
}

fn refused(reason: RefusalReason) -> Expected {
    Expected::Refused([reason].into())
}

fn all_differ<T: Ord>(items: impl IntoIterator<Item = T>) -> bool {
    let mut seen = BTreeSet::new();
    items.into_iter().all(|item| seen.insert(item))
}

fn is_malformed(request: &Request) -> bool {
    match request {
        Request::AddAttachment(it) => matches!(
            it.label(),
            AttachmentLabel::Unspecified | AttachmentLabel::Guidance | AttachmentLabel::Feedback
        ),
        Request::Declare(it) => {
            it.risk_level.is_none()
                && it.sensitive_areas.is_empty()
                && it.custom_sensitive_areas.is_empty()
                && it.judgement_call.is_none()
                && !it.touches_interface
        }
        Request::Plan(it) => !all_differ(it.changes.iter().map(|change| &change.key)),
        Request::SelfReview(it) => {
            it.results.is_empty()
                || !all_differ(it.results.iter().map(|result| result.reviewer))
                || it.results.iter().any(|it| {
                    it.result() == ReviewResult::CouldNotRun && it.reviewer() != Reviewer::Interface
                })
        }
        Request::Verdict(it) => {
            it.changes.is_empty()
                || !all_differ(it.changes.iter().map(|change| &change.change))
                || it.changes.iter().any(|change| {
                    let may_name_files = change.commit.is_some() && change.should_be_read;
                    !may_name_files && !change.files.is_empty()
                })
        }
        Request::Opened(it) => {
            it.changes.is_empty()
                || it.changes.iter().any(|it| it.url.contains("/pull/0"))
                || !(all_differ(it.changes.iter().map(|change| &change.change))
                    && all_differ(it.changes.iter().map(|change| &change.url))
                    && all_differ(it.changes.iter().map(|change| &change.branch)))
        }
        _ => false,
    }
}

impl World {
    pub fn new(tasks: Vec<NewTask>) -> Self {
        let tasks = tasks.into_iter().map(|new| Task {
            new,
            is_complete: false,
            is_cancelled: false,
            is_rejected: false,
            pull_requests: vec![],
            report: None,
        });
        Self {
            tasks: tasks.collect(),
            workers: vec![Worker::default(); WORKERS.len()],
            claims: vec![],
            attachments: vec![],
            moves: 0,
            texts: 0,
            expected: Expected::Answered,
            request: None,
            timed_out: vec![],
            ended: vec![],
            reached: BTreeMap::new(),
        }
    }

    pub fn task(&self, id: i64) -> Option<&Task> {
        self.tasks.get(usize::try_from(id).ok()?.checked_sub(1)?)
    }

    fn task_mut(&mut self, id: i64) -> &mut Task {
        let index = usize::try_from(id - 1).unwrap();
        &mut self.tasks[index]
    }

    pub fn ids(&self) -> impl Iterator<Item = i64> {
        (1..).take(self.tasks.len())
    }

    pub fn latest_claim(&self, worker: usize) -> Option<&Claim> {
        self.workers[worker].claim.map(|claim| &self.claims[claim])
    }

    pub fn held_claim(&self, worker: usize) -> Option<&Claim> {
        self.latest_claim(worker)
            .filter(|claim| claim.end.is_none())
    }

    pub fn claim_on(&self, task: i64) -> Option<&Claim> {
        self.claims
            .iter()
            .find(|claim| claim.task == task && claim.end.is_none())
    }

    pub fn state(&self, id: i64) -> TaskState {
        let task = self.task(id).unwrap();
        if task.is_cancelled {
            TaskState::Cancelled
        } else if task.is_complete {
            TaskState::Complete
        } else if let Some(claim) = self.claim_on(id) {
            if claim.waits_for_review() {
                TaskState::WaitingForReview
            } else {
                TaskState::Claimed
            }
        } else if task.new.depends_on.iter().all(|&id| self.is_complete(id)) {
            TaskState::Ready
        } else {
            TaskState::Blocked
        }
    }

    pub fn is_complete(&self, id: i64) -> bool {
        self.task(id).is_some_and(|task| task.is_complete)
    }

    pub fn attachment(&self, id: i64) -> Option<&Attachment> {
        self.attachments.iter().find(|it| it.id == id)
    }

    pub fn may_read_task(&self, worker: usize, id: i64) -> bool {
        self.held_claim(worker)
            .and_then(|claim| self.task(claim.task))
            .zip(self.task(id))
            .is_some_and(|(held, named)| held.new.project == named.new.project)
    }

    pub fn may_read_words_of_workers_on(&self, worker: usize, id: i64) -> bool {
        self.held_claim(worker).is_some_and(|claim| {
            let depends_on = &self.task(claim.task).unwrap().new.depends_on;
            claim.task == id || depends_on.contains(&id)
        })
    }

    pub fn may_read(&self, worker: usize, attachment: &Attachment) -> bool {
        if attachment.claim.is_none() {
            self.may_read_task(worker, attachment.task)
        } else {
            self.may_read_words_of_workers_on(worker, attachment.task)
        }
    }

    pub fn unused(&self, worker: usize, label: AttachmentLabel) -> Option<&Attachment> {
        let claim = self.workers[worker].claim;
        let mut newest_first = self.attachments.iter().rev();
        newest_first
            .find(|it| claim.is_some() && it.claim == claim && it.label == label && !it.is_named)
    }

    pub fn used(&self, worker: usize, label: AttachmentLabel) -> Option<i64> {
        let claim = self.workers[worker].claim?;
        let mut own = self.attachments.iter().filter(|it| it.claim == Some(claim));
        own.find(|it| it.label == label && it.is_named)
            .map(|it| it.id)
    }

    pub fn of_another_claim(&self, worker: usize, label: AttachmentLabel) -> Option<i64> {
        let claim = self.workers[worker].claim?;
        let others = self.attachments.iter().filter(|it| {
            it.claim.is_some_and(|other| other != claim)
                && it.label == label
                && self.may_read(worker, it)
        });
        others.min_by_key(|it| it.is_named).map(|it| it.id)
    }

    pub fn is_of_an_indirect_dependency(&self, worker: usize, attachment: &Attachment) -> bool {
        let Some(claim) = self.held_claim(worker) else {
            return false;
        };
        let depends_on = |id: i64| &self.task(id).unwrap().new.depends_on;
        let mut direct = depends_on(claim.task).iter();
        attachment.claim.is_some()
            && !self.may_read(worker, attachment)
            && direct.any(|&id| depends_on(id).contains(&attachment.task))
    }

    fn unread(&self, claim: &Claim) -> Option<i64> {
        self.every_unread(claim).next()
    }

    pub fn every_unread(&self, claim: &Claim) -> impl Iterator<Item = i64> {
        self.attachments
            .iter()
            .filter(|it| {
                it.task == claim.task && it.claim.is_none() && !claim.read.contains(&it.id)
            })
            .map(|it| it.id)
    }

    fn find(&self, worker: usize, document: Document) -> i64 {
        let found = match document {
            Document::Unused(label) => self.unused(worker, label).map(|it| it.id),
            Document::Used(label) => self.used(worker, label),
            Document::OfAnotherClaim(label) => self.of_another_claim(worker, label),
            Document::Unread => self.held_claim(worker).and_then(|claim| self.unread(claim)),
            Document::Numbered(number) => number
                .checked_rem(self.attachments.len())
                .map(|index| self.attachments[index].id),
            Document::Nowhere => None,
        };
        found.unwrap_or(NOWHERE)
    }

    pub fn resolved(&self, call: &Call) -> Request {
        let mut request = call.request.clone();
        if let Some(task) = request.task() {
            *task = match call.task {
                Which::Held => self
                    .latest_claim(call.worker)
                    .map_or(NOWHERE, |claim| claim.task),
                Which::Numbered(id) => id,
            };
        }
        for (id, document) in request.attachments().into_iter().zip(&call.attachments) {
            *id = self.find(call.worker, *document);
        }
        let task = self.latest_claim(call.worker).map_or(0, |claim| claim.task);
        request.about(0, task)
    }

    pub fn without_what_it_may_not_read(
        &self,
        worker: usize,
        request: &Request,
    ) -> Option<Request> {
        let latest = self.latest_claim(worker);
        if latest.is_some_and(|claim| claim.repeats(request)) {
            return None;
        }
        let mut hidden = request.clone();
        let own = latest.map(|claim| claim.task);
        if let Some(task) = hidden.task()
            && Some(*task) != own
            && !self.may_read_task(worker, *task)
        {
            *task = NOWHERE;
        }
        for id in hidden.attachments() {
            let named = self.attachment(*id);
            if !named.is_some_and(|named| self.may_read(worker, named)) {
                *id = NOWHERE;
            }
        }
        (hidden != *request).then_some(hidden)
    }

    pub fn has_another_waiting(&self, worker: usize) -> bool {
        (0..self.workers.len()).any(|other| other != worker && self.is_waiting(other))
    }

    pub fn is_waiting(&self, worker: usize) -> bool {
        self.workers[worker].waits.is_some()
    }

    fn reach(&mut self, what: &'static str) {
        *self.reached.entry(what).or_default() += 1;
    }

    pub fn take(&mut self, step: &Step) {
        self.timed_out.clear();
        self.ended.clear();
        self.request = None;
        for (index, worker) in self.workers.iter_mut().enumerate() {
            if worker.waits.take_if(|waits| waits.is_brief).is_some() {
                self.timed_out.push(index);
            }
        }
        self.expected = match step {
            Step::HostSide(does, task) => Expected::HostSide {
                is_accepted: self.host_side(*does, *task).is_some(),
            },
            Step::Call(call) => self.call(call.worker, self.resolved(call)),
            Step::MakesItsLastMoveAgain(worker) => {
                let last = self.latest_claim(*worker);
                match last.and_then(|claim| claim.last_move.clone()) {
                    None => self.call(*worker, Request::Hello(HelloRequest::default())),
                    Some(request) => {
                        let expected = self.call(*worker, request);
                        if expected.is_accepted() {
                            self.reach("a Move made again");
                        }
                        expected
                    }
                }
            }
        };
        for index in 0..self.workers.len() {
            if self.workers[index].waits.is_some() {
                let ends = self.ends_of_wait(index);
                if !ends.is_empty() {
                    self.workers[index].waits = None;
                    self.ended.push((index, ends));
                }
            }
        }
    }

    fn call(&mut self, worker: usize, request: Request) -> Expected {
        let expected = self.judge(worker, &request);
        match expected {
            Expected::Lost => self.reach("no longer held"),
            Expected::Refused(ref reasons) => {
                self.reach("refused");
                let claim = self.held_claim(worker);
                let was_allowed = claim.is_some_and(|claim| {
                    let Request::Opened(opened) = &request else {
                        return false;
                    };
                    let before = claim.dropped_verdict.as_ref();
                    let heads = opened.changes.iter().map(|it| (&it.change, &it.head));
                    claim.verdict.is_none()
                        && before.is_some_and(|before| {
                            heads.eq(before.commits.iter().map(|(key, head)| (key, head)))
                        })
                });
                if was_allowed {
                    self.reach("pull requests of a dropped Verdict");
                }
                if let (Some(only), 1) = (reasons.first(), reasons.len()) {
                    self.reach(only.as_str_name());
                }
            }
            _ => self.reach(request.name()),
        }
        self.request = Some(request);
        expected
    }

    fn judge(&mut self, worker: usize, request: &Request) -> Expected {
        let is_malformed = is_malformed(request);
        if worker == PENDING && !matches!(request, Request::Hello(_)) {
            let reasons = [
                (true, RefusalReason::WorkerPending),
                (is_malformed, RefusalReason::Field),
            ];
            return Expected::Refused(refused_for(reasons).collect());
        }
        match request {
            Request::Hello(_) | Request::CheckIn(_) => return Expected::Answered,
            Request::NextTask(_) => return self.next_task(worker),
            _ => {}
        }
        if is_malformed {
            return refused(RefusalReason::Field);
        }
        let named = request.clone().task().copied();
        let Some(index) = self.workers[worker].claim else {
            return refused(RefusalReason::NoTaskHeld);
        };
        let claim = &self.claims[index];
        if let Some(end) = claim.end {
            let names_it = named == Some(claim.task);
            let is_repeated = claim.repeats(request);
            return match end {
                End::Lost(_) if names_it => Expected::Lost,
                End::Completed if is_repeated => Expected::Answered,
                _ => refused(RefusalReason::NoTaskHeld),
            };
        }
        match request {
            Request::ListProjectTasks(_) => Expected::Answered,
            Request::GetTask(it) if self.may_read_task(worker, it.task_id) => {
                self.looks_at(worker, it.task_id);
                Expected::Answered
            }
            Request::GetAttachment(it) => self.reads(worker, index, it.attachment_id),
            _ if named != Some(claim.task) => refused(RefusalReason::NotAllowed),
            Request::ConfirmStart(_) => {
                self.claims[index].is_confirmed = true;
                Expected::Answered
            }
            Request::Wait(it) => self.waits(worker, it.hold_ms == 1),
            Request::Stuck(it) => {
                self.claims[index].stuck = Some(it.reason.clone());
                Expected::Answered
            }
            Request::Resume(_) => {
                self.claims[index].stuck = None;
                Expected::Answered
            }
            Request::AddAttachment(it) => self.adds(index, it),
            Request::Declare(it) => self.declares(index, it),
            _ => self.moves(worker, index, request),
        }
    }

    fn next_task(&mut self, worker: usize) -> Expected {
        if let Some(claim) = self.held_claim(worker) {
            return Expected::Holds {
                task: claim.task,
                is_newly_claimed: !claim.is_confirmed,
            };
        }
        let repository = WORKERS[worker].1;
        let claimable = self.ids().filter(|&id| {
            let new = &self.task(id).unwrap().new;
            let is_for_it = new.repository.is_none() || new.repository == repository;
            is_for_it && self.state(id) == TaskState::Ready
        });
        let most_urgent = |id: &i64| {
            let priority = self.task(*id).unwrap().new.priority as i32;
            (priority, -id)
        };
        let Some(task) = claimable.max_by_key(most_urgent) else {
            self.workers[worker].has_asked_since = true;
            return Expected::HoldsNothing;
        };
        if self.claims.iter().any(|claim| claim.task == task) {
            self.reach("claimed again after a release");
        }
        if !self.task(task).unwrap().new.depends_on.is_empty() {
            self.reach("claimed with a dependency");
        }
        self.workers[worker] = Worker {
            claim: Some(self.claims.len()),
            ..Worker::default()
        };
        self.claims.push(Claim::new(worker, task));
        self.look_for_starts();
        Expected::Holds {
            task,
            is_newly_claimed: true,
        }
    }

    pub fn last_lost(&self, worker: usize) -> Option<(i64, ClaimEnd)> {
        let claim = self.latest_claim(worker)?;
        match claim.end {
            Some(End::Lost(end)) if !self.workers[worker].has_asked_since => {
                Some((claim.task, end))
            }
            _ => None,
        }
    }

    fn looks_at(&mut self, worker: usize, task: i64) {
        let mut on_it = self.attachments.iter().filter(|it| it.task == task);
        if on_it.any(|it| !self.may_read(worker, it)) {
            self.reach("read a Task without what its Worker wrote");
        }
    }

    fn reads(&mut self, worker: usize, claim: usize, id: i64) -> Expected {
        let named = self.attachment(id);
        if named.is_some_and(|it| self.is_of_an_indirect_dependency(worker, it)) {
            self.reach("asked for what an indirect dependency's Worker wrote");
        }
        let Some(named) = self.attachment(id).filter(|it| self.may_read(worker, it)) else {
            return refused(RefusalReason::NotAllowed);
        };
        let own = self.claims[claim].task;
        let (is_host_written, task) = (named.claim.is_none(), named.task);
        if is_host_written && task == own {
            self.claims[claim].read.insert(id);
        } else if !is_host_written && task != own {
            self.reach("read what a dependency's Worker wrote");
        }
        Expected::Answered
    }

    fn ends_of_wait(&self, worker: usize) -> Vec<WaitEnds> {
        let claim = self.latest_claim(worker).unwrap();
        match claim.end {
            Some(End::Lost(_)) => return vec![WaitEnds::Lost],
            Some(End::Completed) => return vec![WaitEnds::NotWaiting],
            None => {}
        }
        let is_to_revise = claim.is_to_revise();
        if !claim.is_stuck() && !claim.waits_for_review() && !is_to_revise {
            let is_approved = claim.approved().is_some();
            return vec![if is_approved {
                WaitEnds::Approved
            } else {
                WaitEnds::NotWaiting
            }];
        }
        let sent_back = claim.sent_back.iter().filter(|it| {
            let has_answered = claim.is_stuck() && claim.read.contains(&it.feedback);
            is_to_revise && !has_answered
        });
        let sent_back = sent_back.map(|it| WaitEnds::SentBack(it.feedback));
        let unread = self.unread(claim).map(WaitEnds::Attachment);
        sent_back.chain(unread).collect()
    }

    fn waits(&mut self, worker: usize, is_brief: bool) -> Expected {
        let ends = self.ends_of_wait(worker);
        if !ends.is_empty() {
            return Expected::StopsWaiting(ends);
        }
        let older = self.workers[worker].waits.replace(Waiting { is_brief });
        if older.is_some() {
            self.reach("a Wait that ends an older one");
        }
        self.reach("a held Wait");
        if self.workers.iter().filter(|it| it.waits.is_some()).count() > 1 {
            self.reach("Waits of two Workers at once");
        }
        Expected::Waits
    }

    fn adds(&mut self, claim: usize, add: &AddAttachmentRequest) -> Expected {
        let same = self.attachments.iter().find(|it| {
            it.claim == Some(claim)
                && !it.is_named
                && (it.label, &it.change, &it.text) == (add.label(), &add.change, &add.text)
        });
        if let Some(same) = same {
            return Expected::Attachment(same.id);
        }
        let is_known = |key| self.claims[claim].position(key).is_some();
        if !add.change.as_deref().is_none_or(is_known) {
            return refused(RefusalReason::NoSuchChange);
        }
        let task = self.claims[claim].task;
        let (change, text) = (add.change.clone(), add.text.clone());
        Expected::Attachment(self.attach(task, Some(claim), add.label(), change, text))
    }

    fn attach(
        &mut self,
        task: i64,
        claim: Option<usize>,
        label: AttachmentLabel,
        change: Option<String>,
        text: String,
    ) -> i64 {
        let id = i64::try_from(self.attachments.len()).unwrap() + 1;
        self.attachments.push(Attachment {
            id,
            task,
            claim,
            label,
            change,
            text,
            is_named: false,
        });
        id
    }

    fn declares(&mut self, claim: usize, declare: &DeclareRequest) -> Expected {
        let claim = &mut self.claims[claim];
        let Some(position) = claim.position(&declare.change) else {
            let reasons = [
                (!claim.is_confirmed, RefusalReason::StartNotConfirmed),
                (true, RefusalReason::NoSuchChange),
            ];
            return Expected::Refused(refused_for(reasons).collect());
        };
        let change = &mut claim.changes[position];
        let lowest = change.values.risk;
        let calls = declare.judgement_call.clone().into_iter().collect();
        let more = values_of(&ChangeValues {
            risk_level: declare.risk_level.unwrap_or(lowest),
            sensitive_areas: declare.sensitive_areas.clone(),
            custom_sensitive_areas: declare.custom_sensitive_areas.clone(),
            judgement_calls: calls,
            touches_interface: declare.touches_interface,
        });
        let mut values = change.values.clone();
        let is_lowered = more.risk < lowest;
        values.add(more);
        let is_too_late = values != change.values && claim.verdict.is_some();
        let reasons = [
            (is_lowered, RefusalReason::RiskLowered),
            (is_too_late, RefusalReason::VerdictAccepted),
        ];
        let reasons: BTreeSet<_> = refused_for(reasons).collect();
        if !reasons.is_empty() {
            return Expected::Refused(reasons);
        }
        change.values = values;
        Expected::Answered
    }

    fn moves(&mut self, worker: usize, index: usize, request: &Request) -> Expected {
        let claim = &self.claims[index];
        if claim.repeats(request) && is_the_same_again(claim, request) {
            return Expected::Answered;
        }
        let named: Vec<_> = request
            .clone()
            .attachments()
            .into_iter()
            .map(|id| *id)
            .collect();
        let may_name = |id: &i64| {
            self.attachment(*id)
                .is_some_and(|it| self.may_read(worker, it))
        };
        if !named.iter().all(may_name) {
            return refused(RefusalReason::NotAllowed);
        }
        let mut reasons = self.refused_for_its_order(index, request);
        reasons.extend(self.refused_for_its_attachments(index, request, &named));
        reasons.extend(match request {
            Request::Plan(it) => self.refused_for_its_split(index, it),
            Request::Implement(it) => self.refused_for_its_build(index, it),
            Request::Checks(it) => self.refused_for_its_checks(index, it),
            Request::SelfReview(it) => self.refused_for_its_reviews(index, it),
            Request::Verdict(it) => self.refused_for_its_judgement(index, it),
            Request::Opened(it) => self.refused_for_its_pull_requests(index, it),
            Request::Report(it) => refused_for_its_commit(worker, it),
            _ => BTreeSet::new(),
        });
        if !reasons.is_empty() {
            return Expected::Refused(reasons);
        }
        match request {
            Request::Plan(it) => self.plans(index, it),
            Request::Implement(it) => self.implements(index, it),
            Request::Checks(it) => self.checks(index, it),
            Request::SelfReview(it) => self.reviews(index, it),
            Request::Verdict(it) => self.recommends(index, it),
            Request::Opened(it) => self.opens(worker, index, it),
            Request::Report(it) => self.reports(index, it),
            _ => {}
        }
        self.moves += 1;
        for attachment in &mut self.attachments {
            attachment.is_named |= named.contains(&attachment.id);
        }
        let claim = &mut self.claims[index];
        claim.last_move = Some(request.clone());
        claim.stuck = None;
        if let Some(sent_back) = &mut claim.sent_back
            && !sent_back.is_taken_up
        {
            sent_back.is_taken_up = true;
            self.reach("a revision after a send-back");
        }
        if matches!(request, Request::Plan(_) | Request::Implement(_)) {
            self.drops_what_allowed_to_open(index);
        }
        Expected::Answered
    }

    fn drops_what_allowed_to_open(&mut self, index: usize) {
        let claim = &mut self.claims[index];
        let Some(dropped) = claim.verdict.take() else {
            return;
        };
        let is_a_second = dropped.is_approved && claim.was_approval_dropped;
        let is_approved = dropped.is_approved;
        claim.was_approval_dropped |= is_approved;
        claim.dropped_verdict = Some(dropped);
        self.reach(if is_approved {
            "a dropped approval"
        } else {
            "a dropped Verdict to open"
        });
        if is_a_second {
            self.reach("a second dropped approval");
        }
    }

    fn refused_for_its_order(&self, index: usize, request: &Request) -> BTreeSet<RefusalReason> {
        let claim = &self.claims[index];
        let is_a_report = self.task(claim.task).unwrap().new.kind == TaskKind::Report;
        let has_plan = claim.has_plan;
        let is_out_of_order = match request {
            Request::Plan(_) => is_a_report && has_plan,
            Request::Report(_) => !is_a_report || !has_plan,
            Request::Opened(_) => !claim.is_to_open(),
            _ => is_a_report || !has_plan,
        };
        let revises = matches!(request, Request::Plan(_) | Request::Implement(_));
        let may_follow = matches!(request, Request::Opened(_)) || (claim.is_to_open() && revises);
        let is_judged = claim.verdict.is_some() && !may_follow;
        refused_for([
            (!claim.is_confirmed, RefusalReason::StartNotConfirmed),
            (is_out_of_order, RefusalReason::MoveOutOfOrder),
            (is_judged, RefusalReason::VerdictAccepted),
            (claim.is_to_revise() && !revises, RefusalReason::SentBack),
        ])
        .collect()
    }

    fn refused_for_its_attachments(
        &self,
        index: usize,
        request: &Request,
        named: &[i64],
    ) -> BTreeSet<RefusalReason> {
        let label = match request {
            Request::Plan(_) => AttachmentLabel::Plan,
            Request::Implement(_) => AttachmentLabel::Evidence,
            Request::Checks(_) => AttachmentLabel::Checks,
            Request::SelfReview(_) => AttachmentLabel::SelfReview,
            Request::Verdict(_) => AttachmentLabel::VerdictReasons,
            _ => AttachmentLabel::Report,
        };
        let named = named.iter().map(|&id| self.attachment(id).unwrap());
        named
            .flat_map(|it| {
                let is_own = it.claim == Some(index);
                refused_for([
                    (!is_own, RefusalReason::AttachmentOfAnotherClaim),
                    (it.label != label, RefusalReason::AttachmentLabel),
                    (is_own && it.is_named, RefusalReason::AttachmentUsed),
                ])
            })
            .collect()
    }

    fn refused_for_its_split(&self, index: usize, plan: &PlanRequest) -> BTreeSet<RefusalReason> {
        let claim = &self.claims[index];
        let new = &self.task(claim.task).unwrap().new;
        if new.kind == TaskKind::Report {
            let has_changes = !plan.changes.is_empty();
            return refused_for([(has_changes, RefusalReason::ChangesNotTaken)]).collect();
        }
        let of_a_change = plan.changes.iter().flat_map(|planned| {
            let values = values_of(planned.values.as_ref().unwrap());
            let is_below = new
                .minimum_risk
                .is_some_and(|least| values.risk < least as i32);
            let kept = claim.position(&planned.key);
            let kept = kept.map(|position| &claim.changes[position].values);
            let is_lowered = kept.is_some_and(|kept| values.risk < kept.risk);
            let is_left_out = kept.is_some_and(|kept| {
                !values.areas.is_superset(&kept.areas)
                    || (kept.touches_interface && !values.touches_interface)
            });
            refused_for([
                (is_below, RefusalReason::RiskBelowMinimum),
                (is_lowered, RefusalReason::RiskLowered),
                (is_left_out, RefusalReason::ValueLeftOut),
                (
                    claim.has_dropped(&planned.key),
                    RefusalReason::ChangeDropped,
                ),
            ])
        });
        let keys = plan.changes.iter().map(|planned| &planned.key);
        let added = keys.filter(|key| claim.position(key).is_none()).count();
        let of_the_plan = refused_for([
            (plan.changes.is_empty(), RefusalReason::NoChanges),
            (
                claim.keys + added > MOST_CHANGES_OF_A_CLAIM,
                RefusalReason::TooManyChanges,
            ),
        ]);
        of_a_change.chain(of_the_plan).collect()
    }

    fn plans(&mut self, index: usize, plan: &PlanRequest) {
        let claim = &self.claims[index];
        let is_first = !claim.has_plan;
        let mut changes = vec![];
        let mut added = 0;
        for planned in &plan.changes {
            let values = values_of(planned.values.as_ref().unwrap());
            if let Some(position) = claim.position(&planned.key) {
                let mut kept = claim.changes[position].clone();
                kept.values.add(values);
                changes.push(kept);
            } else {
                added += 1;
                changes.push(Change::new(&planned.key, values));
            }
        }
        let claim = &mut self.claims[index];
        claim.keys += added;
        claim.has_plan = true;
        let before = std::mem::replace(&mut claim.changes, changes);
        let is_kept = |old: &Change| claim.changes.iter().any(|it| it.key == old.key);
        let dropped: Vec<_> = before.into_iter().filter(|old| !is_kept(old)).collect();
        let drops_a_change = !dropped.is_empty();
        claim.dropped.extend(dropped);
        if !is_first {
            self.reach("a revised split");
        }
        if drops_a_change {
            self.reach("a dropped Change");
        }
    }

    fn look_for_starts(&mut self) {
        for index in 0..self.claims.len() {
            let task = self.task(self.claims[index].task).unwrap();
            let in_its_repository = |id: &&i64| {
                let dependency = self.task(**id).unwrap();
                dependency.new.repository == task.new.repository
            };
            let dependencies = task.new.depends_on.iter().filter(in_its_repository);
            let urls: BTreeSet<_> = dependencies
                .flat_map(|id| &self.task(*id).unwrap().pull_requests)
                .map(|it| &it.url)
                .collect();
            let all = self.tasks.iter().flat_map(|task| &task.pull_requests);
            let followed = all.filter(|it| urls.contains(&it.url));
            let starts: Vec<_> = followed
                .map(|it| commits::index_of(&it.head).unwrap())
                .collect();
            self.claims[index].starts.extend(starts);
        }
    }

    fn refused_for_its_build(
        &self,
        index: usize,
        built: &ImplementRequest,
    ) -> BTreeSet<RefusalReason> {
        let claim = &self.claims[index];
        let Some(position) = claim.position(&built.change) else {
            return [RefusalReason::NoSuchChange].into();
        };
        if claim.is_above_an_unbuilt_one(position) {
            return [RefusalReason::ChangeBelowNotImplemented].into();
        }
        let below = position.checked_sub(1);
        let below = below.and_then(|below| claim.changes[below].head());
        let Some(base) = built.base.as_deref().or(below) else {
            return [RefusalReason::NoBase].into();
        };
        let is_elsewhere = below.is_some_and(|head| base != head);
        let (base, head) = (commits::index_of(base), commits::index_of(&built.head));
        let is_built_on_it = head
            .zip(base)
            .is_some_and(|(head, base)| commits::is_built_on(head, base));
        let hides = below.is_none()
            && base.is_some_and(|base| claim.holds_an_earlier_build(base, &built.change));
        refused_for([
            (is_elsewhere, RefusalReason::BaseNotTheHeadBelow),
            (head.is_none(), RefusalReason::NotFetched),
            (
                head.is_some() && !is_built_on_it,
                RefusalReason::BaseNotAnAncestor,
            ),
            (hides, RefusalReason::BaseHoldsAnotherChange),
        ])
        .collect()
    }

    fn implements(&mut self, index: usize, built: &ImplementRequest) {
        let claim = &self.claims[index];
        let position = claim.position(&built.change).unwrap();
        let below = position.checked_sub(1);
        let base = match below {
            None => commits::index_of(built.base.as_ref().unwrap()).unwrap(),
            Some(below) => claim.changes[below].built.unwrap().1,
        };
        let head = commits::index_of(&built.head).unwrap();
        let claim = &mut self.claims[index];
        let change = &mut claim.changes[position];
        change.built = Some((base, head));
        change.is_watched |= commits::is_watched(&commits::diff(base, head));
        let is_watched = change.is_watched;
        claim.builds.push(Build {
            change: built.change.clone(),
            base,
            head,
        });
        if below.is_none() {
            claim.built_as_lowest = Some(built.change.clone());
        } else if claim.built_as_lowest.as_ref() == Some(&built.change) {
            claim.built_as_lowest = None;
        }
        let is_due_above = claim
            .changes
            .get(position + 1)
            .is_some_and(|it| it.built.is_some())
            && !claim.is_current(position + 1);
        if is_due_above {
            self.reach("a Change due again");
        }
        if is_watched {
            self.reach("a Watched Path that matched");
        }
    }

    fn refused_for_its_checks(
        &self,
        index: usize,
        checks: &ChecksRequest,
    ) -> BTreeSet<RefusalReason> {
        let claim = &self.claims[index];
        let Some(position) = claim.position(&checks.change) else {
            return [RefusalReason::NoSuchChange].into();
        };
        if claim.is_above_an_unbuilt_one(position) {
            return [RefusalReason::ChangeBelowNotImplemented].into();
        }
        let head = claim.changes[position].head();
        let is_elsewhere = head.is_some_and(|head| checks.commit != head);
        refused_for([
            (
                !claim.is_current(position),
                RefusalReason::ChangeNotImplemented,
            ),
            (is_elsewhere, RefusalReason::CommitNotTheHead),
        ])
        .collect()
    }

    fn checks(&mut self, index: usize, checks: &ChecksRequest) {
        let claim = &mut self.claims[index];
        let position = claim.position(&checks.change).unwrap();
        let change = &mut claim.changes[position];
        let (_, head) = change.built.unwrap();
        change.checks = Some((head, checks.result() != ChecksResult::Fail));
    }

    fn refused_for_its_reviews(
        &self,
        index: usize,
        given: &SelfReviewRequest,
    ) -> BTreeSet<RefusalReason> {
        let claim = &self.claims[index];
        let Some(position) = claim.position(&given.change) else {
            return [RefusalReason::NoSuchChange].into();
        };
        if claim.is_above_an_unbuilt_one(position) {
            return [RefusalReason::ChangeBelowNotImplemented].into();
        }
        let change = &claim.changes[position];
        let results: BTreeSet<_> = given.results.iter().map(ReviewerResult::reviewer).collect();
        let mut required = change.required_reviewers().into_iter();
        refused_for([
            (
                !claim.is_current(position),
                RefusalReason::ChangeNotImplemented,
            ),
            (!change.has_passed_checks(), RefusalReason::ChecksNotPassed),
            (
                required.any(|it| !results.contains(&it)),
                RefusalReason::ReviewMissing,
            ),
        ])
        .collect()
    }

    fn reviews(&mut self, index: usize, given: &SelfReviewRequest) {
        let claim = &mut self.claims[index];
        let position = claim.position(&given.change).unwrap();
        let change = &mut claim.changes[position];
        let (base, head) = change.built.unwrap();
        for given in &given.results {
            let review = Review {
                of: commits::diff(base, head),
                values: change.values.reviewed(),
                result: given.result(),
            };
            change.reviews.insert(given.reviewer(), review);
        }
    }

    fn refused_for_its_judgement(
        &self,
        index: usize,
        given: &VerdictRequest,
    ) -> BTreeSet<RefusalReason> {
        let claim = &self.claims[index];
        let named = |key: &str| given.changes.iter().find(|said| said.change == key);
        let is_unknown = |said: &ChangeInVerdict| claim.position(&said.change).is_none();
        if !claim.has_plan || given.changes.iter().any(is_unknown) {
            return [RefusalReason::NoSuchChange].into();
        }
        let of_a_change = claim.changes.iter().enumerate().flat_map(|(position, it)| {
            let said = named(&it.key);
            let commit = said.and_then(|said| said.commit.as_deref());
            let is_built = claim.is_built_up_to(position);
            let is_elsewhere = commit.is_some() && commit != it.head();
            let is_unnamed = said.is_some() && commit.is_none();
            refused_for([
                (said.is_none(), RefusalReason::ChangeLeftOut),
                (
                    commit.is_some() && !is_built,
                    RefusalReason::ChangeNotImplemented,
                ),
                (is_built && is_unnamed, RefusalReason::CommitLeftOut),
                (is_built && is_elsewhere, RefusalReason::CommitNotTheHead),
            ])
        });
        let has_cause = claim.has_cause() || given.changes.iter().any(states_a_cause);
        let is_to_open = given.recommendation() == Recommendation::Open;
        let is_due = claim
            .first_due()
            .is_some_and(|(_, due)| due == Due::Implement);
        let of_the_task = refused_for([
            (is_to_open && has_cause, RefusalReason::CauseForReview),
            (!is_to_open && !has_cause, RefusalReason::NoCauseForReview),
            (is_due, RefusalReason::ChangeNotImplemented),
        ]);
        of_a_change.chain(of_the_task).collect()
    }

    fn recommends(&mut self, index: usize, given: &VerdictRequest) {
        let claim = &self.claims[index];
        let is_through = claim.first_due().is_none();
        let is_base_unchecked = claim.is_base_unchecked();
        let was_sent_back = claim.sent_back.is_some();
        let was_approval_dropped = claim.was_approval_dropped;
        let says_none = !given.changes.iter().any(states_a_cause);
        let rests_on_dropped = says_none && claim.has_only_dropped_causes();
        let commits = given.changes.iter().filter_map(|said| {
            let commit = said.commit.clone()?;
            Some((said.change.clone(), commit))
        });
        let is_to_open = given.recommendation() == Recommendation::Open;
        self.claims[index].verdict = Some(Verdict {
            id: self.moves + 1,
            is_to_open,
            is_approved: false,
            is_all_built: given.changes.iter().all(|said| said.commit.is_some()),
            commits: commits.collect(),
        });
        self.reach(if is_to_open {
            "a Verdict to open"
        } else {
            "a Verdict to review first"
        });
        if rests_on_dropped {
            self.reach("a Verdict whose causes were dropped");
        }
        if !is_through {
            self.reach("a Verdict on a Change that is not through");
        }
        if is_base_unchecked {
            self.reach("a Verdict on a base that could not be checked");
        }
        if was_sent_back {
            self.reach("another Verdict after a send-back");
        }
        if was_approval_dropped {
            self.reach("another Verdict after a dropped approval");
        }
    }

    fn refused_for_its_pull_requests(
        &self,
        index: usize,
        opened: &OpenedRequest,
    ) -> BTreeSet<RefusalReason> {
        let claim = &self.claims[index];
        let Some(verdict) = claim.verdict.as_ref().filter(|it| it.is_to_open) else {
            return BTreeSet::new();
        };
        let repository = self.task(claim.task).unwrap().new.repository.unwrap();
        let start = pull_requests_of(repository);
        let of_a_change = opened.changes.iter().flat_map(|it| {
            let mut judged = verdict.commits.iter();
            let judged = judged.find(|(key, _)| *key == it.change);
            refused_for([
                (judged.is_none(), RefusalReason::NoSuchChange),
                (
                    judged.is_some_and(|(_, head)| *head != it.head),
                    RefusalReason::HeadNotJudged,
                ),
                (
                    !it.url.starts_with(&start),
                    RefusalReason::PullRequestElsewhere,
                ),
            ])
        });
        let is_opened = |key: &String| opened.changes.iter().any(|it| it.change == *key);
        let is_left_out = !verdict.commits.iter().all(|(key, _)| is_opened(key));
        let of_the_task = refused_for([(is_left_out, RefusalReason::ChangeNotOpened)]);
        of_a_change.chain(of_the_task).collect()
    }

    fn opens(&mut self, worker: usize, index: usize, opened: &OpenedRequest) {
        let claim = &self.claims[index];
        let task = claim.task;
        let is_approved = claim.approved().is_some();
        let in_order = claim.changes.iter().map(|change| {
            let mut opened = opened.changes.iter();
            let opened = opened.find(|it| it.change == change.key).unwrap();
            PullRequest {
                worker: WORKERS[worker].0.into(),
                change: change.key.clone(),
                url: opened.url.clone(),
                branch: opened.branch.clone(),
                head: opened.head.clone(),
            }
        });
        let pull_requests = in_order.collect();
        self.complete(index);
        self.task_mut(task).pull_requests = pull_requests;
        self.look_for_starts();
        self.reach("a Task completed with pull requests");
        if is_approved {
            self.reach("approved pull requests");
        }
    }

    fn reports(&mut self, index: usize, report: &ReportRequest) {
        let task = self.claims[index].task;
        self.complete(index);
        self.task_mut(task).report = Some(Report {
            attachment: report.report_attachment_id,
            commit: report.commit.clone(),
            branch: report.branch.clone(),
        });
        self.reach("a Task completed with a report");
        if report.commit.is_some() {
            self.reach("a report with a commit");
        }
    }

    fn complete(&mut self, index: usize) {
        let claim = &mut self.claims[index];
        claim.end = Some(End::Completed);
        let task = claim.task;
        self.task_mut(task).is_complete = true;
    }

    fn host_side(&mut self, does: HostSide, id: i64) -> Option<()> {
        let index = self
            .claims
            .iter()
            .position(|claim| claim.task == id && claim.end.is_none());
        let task = self.task(id)?;
        let has_ended = task.is_complete || task.is_cancelled;
        let waiting = index.filter(|&index| self.claims[index].waits_for_review());
        match does {
            HostSide::Approves => {
                let claim = &mut self.claims[waiting?];
                claim.may_be_approved().then_some(())?;
                let verdict = claim.verdict.as_mut()?;
                (verdict.is_to_open, verdict.is_approved) = (true, true);
                claim.stuck = None;
                let (is_through, was_sent_back) =
                    (claim.first_due().is_none(), claim.sent_back.is_some());
                let was_approval_dropped = claim.was_approval_dropped;
                self.reach("an approval");
                if !is_through {
                    self.reach("an approval of a Change that is not through");
                }
                if was_sent_back {
                    self.reach("an approval after a send-back");
                }
                if was_approval_dropped {
                    self.reach("an approval after a dropped one");
                }
            }
            HostSide::Guides => {
                (!has_ended).then_some(())?;
                self.write(id, AttachmentLabel::Guidance);
                self.reach("guidance");
            }
            HostSide::SendsBack => {
                let index = waiting?;
                let feedback = self.write(id, AttachmentLabel::Feedback);
                let claim = &mut self.claims[index];
                claim.verdict = None;
                claim.stuck = None;
                claim.sent_back = Some(SentBack {
                    feedback,
                    is_taken_up: false,
                });
                self.reach("a send-back");
            }
            HostSide::Rejects => {
                self.claims[waiting?].end = Some(End::Lost(ClaimEnd::Rejected));
                let task = self.task_mut(id);
                task.is_cancelled = true;
                task.is_rejected = true;
                self.reach("a rejection");
            }
            HostSide::Releases => {
                self.claims[index?].end = Some(End::Lost(ClaimEnd::Released));
                self.reach("a release");
            }
            HostSide::Cancels => {
                (!has_ended).then_some(())?;
                if let Some(index) = index {
                    self.claims[index].end = Some(End::Lost(ClaimEnd::Cancelled));
                }
                self.task_mut(id).is_cancelled = true;
                self.reach("a cancelled Task");
            }
        }
        Some(())
    }

    pub fn host_texts(&self) -> usize {
        self.texts
    }

    fn write(&mut self, task: i64, label: AttachmentLabel) -> i64 {
        self.texts += 1;
        let project = self.task(task).unwrap().new.project;
        let text = format!("- {} {}", host_words(project, task), self.texts);
        self.attach(task, None, label, None, text)
    }
}

fn states_a_cause(said: &ChangeInVerdict) -> bool {
    said.causes().any(|cause| cause != Cause::Unspecified)
}

fn refused_for_its_commit(worker: usize, report: &ReportRequest) -> BTreeSet<RefusalReason> {
    let has_repository = WORKERS[worker].1.is_some();
    let commit = report.commit.as_ref();
    let is_nowhere = commit.is_some_and(|it| commits::index_of(it).is_none());
    refused_for([
        (
            commit.is_some() && !has_repository,
            RefusalReason::CommitNotTaken,
        ),
        (is_nowhere, RefusalReason::NotFetched),
    ])
    .collect()
}

pub fn pull_requests_of(repository: usize) -> String {
    format!("https://github.com/ada/{}/pull/", REPOSITORIES[repository])
}

pub fn host_words(project: usize, task: i64) -> String {
    format!("host-p{project}-t{task}")
}

pub fn secret_words(task: i64) -> String {
    format!("secret-t{task}")
}

pub fn worker_words(what: &str) -> String {
    format!("worker-t0-{what}")
}

pub fn key_on(task: i64, letter: char) -> String {
    if letter == ON_EVERY_TASK {
        return format!("shared-{letter}");
    }
    format!("public-t{task}-{letter}")
}
