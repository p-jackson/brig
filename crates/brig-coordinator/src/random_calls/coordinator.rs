use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use brig_domain::{NewApproval, NewGuidance, NewSendBack, TaskFilter, TaskId, VerdictId};
use brig_proto::host::{
    self, AddGuidanceRequest, AddTasksRequest, CancelTaskRequest, RejectRequest,
    ReleaseTaskRequest, SendBackRequest,
};
use brig_proto::worker::attachment_service_server::AttachmentService;
use brig_proto::worker::next_task_response::Answer as Next;
use brig_proto::worker::worker_service_server::WorkerService;
use brig_proto::worker::{
    self, AddAttachmentResponse, Approval, ApprovedCommit, CheckInResponse, Dependency,
    GetAttachmentResponse, GetTaskResponse, ListProjectTasksResponse, LostTask, NextTaskResponse,
    RefusalReason, Stage, TaskSummary, WaitEnd, WaitResponse,
};
use jiff::Timestamp;
use proptest_state_machine::StateMachineTest;
use tempfile::TempDir;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::watch;
use tokio::task::{JoinHandle, yield_now};
use tokio::time::error::Elapsed;
use tokio::time::timeout;
use tonic::{Code, Status};

use super::commits::make_sandbox;
use super::model::{
    Claim, Due, End, Expected, HostSide, NewTask, PENDING, PROJECTS, REPOSITORIES, Step, WORKERS,
    WaitEnds, World, host_words, secret_words,
};
use super::requests::Request;
use super::stored::{Difference, Files, Rows, Tables, changed_files, files};
use super::strategy::Workers;
use crate::claims::tests::{live, live_in, pending, served};
use crate::implementing::tests::{git, write_program};
use crate::server::tests::{Served, register_repository};
use crate::worker_service::Caller;
use crate::{ChangeError, Clock, ClockHands, Door};

const COLUMNS_OF_A_BUILD: [&str; 8] = [
    "base",
    "head",
    "fingerprint",
    "built_as_lowest",
    "files_changed",
    "files_not_counted",
    "lines_added",
    "lines_removed",
];
const STEP: Duration = Duration::from_secs(1);

pub struct Driven {
    runtime: Rc<Runtime>,
    time: ClockHands,
    served: Served,
    directory: TempDir,
    callers: Vec<Arc<Caller>>,
    before: World,
    tables: Tables,
    rows: Rows,
    files: Files,
    waits: BTreeMap<usize, JoinHandle<Result<Answer, Status>>>,
    _running: watch::Sender<()>,
}

#[derive(Debug)]
enum Answer {
    Next(Box<NextTaskResponse>),
    CheckIn(CheckInResponse),
    Wait(WaitResponse),
    Tasks(ListProjectTasksResponse),
    Task(Box<GetTaskResponse>),
    Attachment(GetAttachmentResponse),
    Added(AddAttachmentResponse),
    Other(String, Option<LostTask>),
}

impl Answer {
    fn other(answer: impl std::fmt::Debug, lost: Option<LostTask>) -> Self {
        Self::Other(format!("{answer:?}"), lost)
    }

    fn lost(&self) -> Option<&LostTask> {
        match self {
            Self::Next(_) | Self::CheckIn(_) | Self::Tasks(_) | Self::Attachment(_) => None,
            Self::Wait(answer) => answer.no_longer_held.as_ref(),
            Self::Task(answer) => answer.no_longer_held.as_ref(),
            Self::Added(answer) => answer.no_longer_held.as_ref(),
            Self::Other(_, lost) => lost.as_ref(),
        }
    }
}

async fn send(caller: Arc<Caller>, request: Request) -> Result<Answer, Status> {
    macro_rules! answered {
        ($call:ident, $request:expr) => {
            caller
                .$call(tonic::Request::new($request))
                .await?
                .into_inner()
        };
        (other $call:ident, $request:expr) => {{
            let answer = answered!($call, $request);
            let lost = answer.no_longer_held.clone();
            Answer::other(answer, lost)
        }};
    }
    Ok(match request {
        Request::Hello(it) => Answer::other(answered!(hello, it), None),
        Request::NextTask(it) => Answer::Next(answered!(next_task, it).into()),
        Request::ConfirmStart(it) => answered!(other confirm_start, it),
        Request::CheckIn(it) => Answer::CheckIn(answered!(check_in, it)),
        Request::Wait(it) => Answer::Wait(answered!(wait, it)),
        Request::Stuck(it) => answered!(other stuck, it),
        Request::Resume(it) => answered!(other resume, it),
        Request::ListProjectTasks(it) => Answer::Tasks(answered!(list_project_tasks, it)),
        Request::GetTask(it) => Answer::Task(answered!(get_task, it).into()),
        Request::GetAttachment(it) => Answer::Attachment(answered!(get_attachment, it)),
        Request::Declare(it) => answered!(other declare, it),
        Request::Plan(it) => answered!(other plan, it),
        Request::Implement(it) => answered!(other implement, it),
        Request::Checks(it) => answered!(other checks, it),
        Request::SelfReview(it) => answered!(other self_review, it),
        Request::Verdict(it) => answered!(other verdict, it),
        Request::Opened(it) => answered!(other opened, it),
        Request::Report(it) => answered!(other report, it),
        Request::AddAttachment(it) => Answer::Added(answered!(add_attachment, it)),
    })
}

#[expect(
    clippy::disallowed_methods,
    reason = "it only ends a test whose call never answers"
)]
async fn soon<T>(what: impl Future<Output = T>) -> Result<T, Elapsed> {
    timeout(Duration::from_secs(20), what).await
}

fn make_checkouts(directory: &Path) {
    let sandbox = directory.join("sandbox");
    make_sandbox(&sandbox);
    let sbx = directory.join("sbx");
    let script = format!("#!/bin/sh\nexec git upload-pack '{}'\n", sandbox.display());
    write_program(&sbx, &script);
    for (repository, name) in REPOSITORIES.iter().enumerate() {
        let from = sandbox.to_str().unwrap();
        let clone = ["clone", "--quiet", "--no-local", "--no-tags", "--template="];
        let of_the_start = ["--single-branch", "--branch", "c0", from, name];
        git(directory, &[&clone[..], &of_the_start].concat());
        let (head, c0) = ("refs/remotes/origin/HEAD", "refs/remotes/origin/c0");
        git(&directory.join(name), &["symbolic-ref", head, c0]);
        let settings = directory.join(name).join(".git/config");
        let mut text = fs::read_to_string(&settings).unwrap();
        for (worker, _) in WORKERS.iter().filter(|(_, of)| *of == Some(repository)) {
            let remote = format!(
                "[remote \"sandbox-brig-{worker}\"]\n\turl = /workspace\n\tuploadpack = {}\n",
                sbx.display()
            );
            text.push_str(&remote);
        }
        fs::write(settings, text).unwrap();
    }
}

fn comes_from(table: &str, request: &Request) -> bool {
    match request {
        Request::Implement(_) => true,
        Request::Verdict(_) => table == "checked_bases",
        _ => false,
    }
}

fn new_task(id: i64, new: &NewTask) -> host::NewTask {
    let kind = match new.kind {
        worker::TaskKind::Report => host::TaskKind::Report,
        _ => host::TaskKind::PullRequest,
    };
    let minimum_risk = new.minimum_risk.map(|_| host::RiskLevel::Medium.into());
    let words = host_words(new.project, id);
    host::NewTask {
        project: PROJECTS[new.project].into(),
        kind: kind.into(),
        repository: new.repository.map(|it| REPOSITORIES[it].into()),
        title: words.clone(),
        description: Some(format!("{words} in full")),
        minimum_risk,
        priority: Some(new.priority.into()),
        depends_on: new.depends_on.clone(),
        ..Default::default()
    }
}

impl Driven {
    async fn start(
        world: &World,
        clock: Clock,
        directory: &Path,
        stopped: watch::Receiver<()>,
    ) -> (Served, Vec<Arc<Caller>>) {
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        for name in REPOSITORIES {
            register_repository(coordinator, name).await;
            sqlx::query("UPDATE repositories SET path = ?1 WHERE name = ?2")
                .bind(directory.join(name).to_str().unwrap())
                .bind(name)
                .execute(coordinator.store.pool())
                .await
                .unwrap();
        }
        for (id, task) in world.ids().zip(&world.tasks) {
            let tasks = vec![new_task(id, &task.new)];
            let tasks = AddTasksRequest { tasks }.try_into().unwrap();
            let added = coordinator.add_tasks(&tasks, Door::Socket).await.unwrap();
            assert_eq!(added.ids[0].0, id);
        }
        let mut callers = vec![];
        for (index, (name, repository)) in WORKERS.into_iter().enumerate() {
            let repository = repository.map(|it| REPOSITORIES[it]);
            let worker = match repository {
                _ if index == PENDING => pending(coordinator, name).await,
                Some(repository) => live_in(coordinator, name, repository).await,
                None => live(coordinator, name).await,
            };
            callers.push(Arc::new(Caller {
                coordinator: Arc::clone(coordinator),
                worker,
                worker_name: name.into(),
                repository_name: repository.map(Into::into),
                stopped: stopped.clone(),
            }));
        }
        (served, callers)
    }

    fn files_now(directory: &Path) -> Files {
        let mut found = Files::new();
        for name in REPOSITORIES {
            files(directory, &directory.join(name), &mut found);
        }
        found
    }

    async fn look(&mut self) -> (Rows, Files) {
        let rows = self.tables.rows(self.served.coordinator.store.pool()).await;
        let files = Self::files_now(self.directory.path());
        let before = std::mem::replace(&mut self.rows, rows);
        (before, std::mem::replace(&mut self.files, files))
    }

    async fn step(&mut self, world: &World, step: &Step) {
        self.time.pass(STEP);
        for worker in &world.timed_out {
            self.wait_ends(world, *worker, &[WaitEnds::NothingYet])
                .await;
        }
        match step {
            Step::HostSide(does, task) => {
                let done = self.host_side(*does, *task).await;
                let is_accepted = done.is_ok();
                assert_eq!(
                    Expected::HostSide { is_accepted },
                    world.expected,
                    "{done:?}"
                );
                self.look().await;
            }
            Step::Call(call) => self.call(world, call.worker).await,
            Step::MakesItsLastMoveAgain(worker) => self.call(world, *worker).await,
        }
        for (worker, ends) in &world.ended {
            self.wait_ends(world, *worker, ends).await;
        }
        self.check_held_waits(2).await;
        let moves_a_task = world.request.as_ref().is_none_or(|request| {
            request.move_kind().is_some() || matches!(request, Request::NextTask(_))
        });
        if moves_a_task && world.expected.is_accepted() {
            self.compare_tasks(world).await;
        }
        self.before = world.clone();
    }

    async fn check_held_waits(&self, looks: usize) {
        for _ in 0..looks {
            sqlx::query("SELECT 1")
                .execute(self.served.coordinator.store.pool())
                .await
                .unwrap();
            yield_now().await;
        }
        for (worker, wait) in &self.waits {
            assert!(
                !wait.is_finished(),
                "ended the Wait of {}",
                WORKERS[*worker].0
            );
        }
    }

    async fn compare_tasks(&self, world: &World) {
        let everything = TaskFilter::default();
        let tasks = self.served.coordinator.tasks(&everything).await.unwrap();
        assert_eq!(tasks.len(), world.tasks.len());
        let now = self.served.coordinator.overview().await.unwrap();
        let waiting = now.waiting.into_iter();
        let mut waiting: Vec<_> = waiting.map(|task| (task.id, task.worker)).collect();
        waiting.sort();
        let listed = tasks.iter().filter(|task| task.waits_for_operator());
        let listed = listed.map(|task| (task.id, task.claim.clone().unwrap().worker));
        assert_eq!(waiting, listed.collect::<Vec<_>>());
        for task in tasks {
            check_summary(world, &task.into());
        }
    }

    async fn host_side(&self, does: HostSide, id: i64) -> Result<(), ChangeError> {
        let coordinator = &self.served.coordinator;
        let latest = self.before.attachments.len();
        let written = self.before.task(id).map(|task| {
            let number = self.before.host_texts() + 1;
            format!("- {} {number}", host_words(task.new.project, id))
        });
        let text = written.unwrap_or_default();
        let verdict_id = self.before.claim_on(id).and_then(|it| it.verdict.as_ref());
        let verdict_id = verdict_id.map_or(1, |verdict| verdict.id);
        let reason = Some(secret_words(id));
        match does {
            HostSide::Approves => {
                let approval = NewApproval {
                    task: TaskId(id),
                    verdict: VerdictId(verdict_id),
                };
                coordinator.approve(&approval).await.map(drop)
            }
            HostSide::Guides => {
                let guidance = NewGuidance::checked(AddGuidanceRequest { id, text }, 1_024);
                let guidance = guidance.unwrap();
                let added = coordinator.add_guidance(&guidance, Door::Socket);
                added
                    .await
                    .map(|it| assert_eq!(it.0, attachment_after(latest)))
            }
            HostSide::SendsBack => {
                let sent = SendBackRequest {
                    id,
                    verdict_id,
                    text,
                };
                let sent = NewSendBack::checked(sent, 1_024).unwrap();
                let sent = coordinator.send_back(&sent, Door::Socket).await;
                sent.map(|(_, it)| assert_eq!(it.0, attachment_after(latest)))
            }
            HostSide::Rejects => {
                let rejection = RejectRequest {
                    id,
                    verdict_id,
                    reason,
                };
                let rejection = rejection.try_into().unwrap();
                coordinator.reject(&rejection, Door::Board).await.map(drop)
            }
            HostSide::Releases => {
                let release = ReleaseTaskRequest { id, reason }.try_into().unwrap();
                coordinator.release_task(&release, Door::Socket).await
            }
            HostSide::Cancels => {
                let cancel = CancelTaskRequest { id, reason }.try_into().unwrap();
                coordinator.cancel_task(&cancel, Door::Board).await
            }
        }
    }

    async fn call(&mut self, world: &World, worker: usize) {
        let request = world.request.clone().unwrap();
        let caller = &self.callers[worker];
        if world.expected == Expected::Waits {
            self.hold(world, worker, request.clone()).await;
        } else {
            let answer = soon(send(Arc::clone(caller), request.clone())).await;
            let answer = answer.unwrap_or_else(|_| panic!("held: {:?}", world.expected));
            let readable = match request {
                Request::NextTask(_) => world,
                _ => &self.before,
            };
            check_words(readable, worker, Some(&request), &answer);
            if let Some(hidden) = self.before.without_what_it_may_not_read(worker, &request) {
                assert!(
                    !world.expected.is_accepted(),
                    "it names what it may not read"
                );
                let nowhere = soon(send(Arc::clone(caller), hidden)).await.unwrap();
                assert_eq!(
                    as_sent(&answer),
                    as_sent(&nowhere),
                    "it tells whether what the call names exists"
                );
            }
            check_answer(world, worker, answer);
        }
        let (rows, files) = self.look().await;
        for difference in self.tables.differences(&rows, &self.rows) {
            let is_allowed = self.is_allowed(world, worker, &request, &difference);
            assert!(is_allowed, "{} changed {difference:?}", WORKERS[worker].0);
        }
        self.check_files(world, worker, &request, &files);
    }

    async fn hold(&mut self, world: &World, worker: usize, request: Request) {
        let caller = Arc::clone(&self.callers[worker]);
        let id = caller.worker;
        let older = self.waits.remove(&worker);
        let wait = tokio::spawn(send(caller, request));
        if let Some(older) = older {
            let ended = soon(older).await.unwrap().unwrap();
            check_words(world, worker, None, &ended);
            check_wait(world, worker, &[WaitEnds::NothingYet], ended);
        }
        let waits = &self.served.coordinator.waits;
        soon(async {
            while !waits.is_held(id) {
                assert!(!wait.is_finished(), "the Wait was not held");
                yield_now().await;
            }
        })
        .await
        .unwrap();
        self.waits.insert(worker, wait);
    }

    async fn wait_ends(&mut self, world: &World, worker: usize, ends: &[WaitEnds]) {
        if let Some(wait) = self.waits.remove(&worker) {
            let ended = soon(wait).await;
            let ended = ended
                .unwrap_or_else(|_| panic!("still held: {ends:?}"))
                .unwrap();
            check_words(world, worker, None, &ended);
            check_wait(world, worker, ends, ended);
        }
    }

    fn is_allowed(
        &self,
        world: &World,
        worker: usize,
        request: &Request,
        difference: &Difference<'_>,
    ) -> bool {
        let Difference {
            table,
            row,
            is_new,
            columns,
        } = difference;
        let only = |allowed: &[&str]| columns.iter().all(|column| allowed.contains(column));
        let id = self.callers[worker].worker.to_string();
        if *table == "workers" {
            return !is_new && row["id"] == id && only(&["last_check_in_at_ms", "quiet_periods"]);
        }
        let Some(claim) = world.workers[worker].claim else {
            return false;
        };
        let task = world.claims[claim].task.to_string();
        let claim = (claim + 1).to_string();
        let is_own =
            |move_id: &str| self.tables.row(&self.rows, "moves", move_id)["claim_id"] == claim;
        let is_own_claim = || row["claim_id"] == claim;
        let is_accepted = world.expected.is_accepted();
        let is_a_move = is_accepted && request.move_kind().is_some();
        let ends_the_claim =
            is_accepted && matches!(request, Request::Opened(_) | Request::Report(_));
        match (*table, is_new) {
            ("claims", true) => {
                let is_claimed = matches!(
                    world.expected,
                    Expected::Holds {
                        is_newly_claimed: true,
                        ..
                    }
                );
                let named = (row["id"], row["task_id"], row["worker_id"]);
                is_claimed && named == (&claim, &task, &id)
            }
            ("claims", false) => {
                row["id"] == claim && only(&columns_of_a_claim(request, is_accepted))
            }
            ("attachments", true) => {
                matches!(world.expected, Expected::Attachment(_))
                    && is_own_claim()
                    && row["task_id"] == task
            }
            ("attachment_reads", true) => {
                let read = self
                    .tables
                    .row(&self.rows, "attachments", row["attachment_id"]);
                is_accepted
                    && matches!(request, Request::GetAttachment(_))
                    && is_own_claim()
                    && read["task_id"] == task
            }
            ("changes", true) => is_a_move && is_own_claim() && matches!(request, Request::Plan(_)),
            ("changes", false) => {
                let is_dropped = columns.contains(&"dropped_by");
                let allowed: &[_] = match request {
                    Request::Plan(_) if is_dropped => columns,
                    Request::Plan(_) => &["position", "declared"],
                    Request::Implement(_) => &COLUMNS_OF_A_BUILD,
                    Request::Declare(_) => &["declared"],
                    _ => &[],
                };
                is_accepted && is_own_claim() && only(allowed)
            }
            ("declarations", true) => {
                is_accepted && is_own_claim() && matches!(request, Request::Declare(_))
            }
            ("moves", true) => {
                let kind = request.move_kind().map(|kind| format!("'{kind}'"));
                is_a_move && is_own_claim() && Some(row["kind"]) == kind.as_deref()
            }
            ("move_attachments" | "reviews", true) => {
                let named = self
                    .tables
                    .row(&self.rows, "attachments", row["attachment_id"]);
                is_a_move && is_own(row["move_id"]) && named["claim_id"] == claim
            }
            ("pull_requests", true) => {
                is_a_move && is_own(row["move_id"]) && matches!(request, Request::Opened(_))
            }
            ("kept_commits", true) => ends_the_claim && is_own(row["move_id"]),
            ("leftovers", true) => {
                ends_the_claim && matches!(request, Request::Report(it) if it.commit.is_some())
            }
            ("tasks", false) => ends_the_claim && row["id"] == task && only(&["completed_at_ms"]),
            ("stuck_reasons", true) => {
                is_accepted && is_own_claim() && matches!(request, Request::Stuck(_))
            }
            ("stuck_reasons", false) => {
                let ends_it = is_a_move || matches!(request, Request::Resume(_));
                is_accepted && ends_it && is_own_claim() && only(&["ended_at_ms", "ended_by"])
            }
            ("fetched_packs", true) => {
                is_own_claim() && matches!(request, Request::Implement(_) | Request::Report(_))
            }
            ("watched_path_matches" | "checked_bases", _) => {
                is_a_move && is_own_claim() && comes_from(table, request)
            }
            _ => false,
        }
    }

    fn check_files(&self, world: &World, worker: usize, request: &Request, before: &Files) {
        let changed = changed_files(before, &self.files);
        let task = world.latest_claim(worker).map_or(0, |claim| claim.task);
        let hidden = REPOSITORIES.map(|name| format!("{name}/.git/refs/brig/{task}/"));
        let may_change = world.expected.is_accepted()
            && matches!(
                request,
                Request::Plan(_) | Request::Implement(_) | Request::Opened(_) | Request::Report(_)
            );
        for name in changed {
            let is_own = hidden.iter().any(|hidden| name.starts_with(hidden));
            assert!(may_change && is_own, "{} changed {name}", WORKERS[worker].0);
        }
    }
}

fn check_words(
    world: &World,
    worker: usize,
    sent: Option<&Request>,
    answer: &Result<Answer, Status>,
) {
    let said = match answer {
        Ok(answer) => format!("{answer:?}"),
        Err(status) => {
            let detail = worker::Refusal::from_status(status);
            format!("{} {detail:?}", status.message())
        }
    };
    let sent = sent.map_or_else(String::new, |sent| format!("{sent:?}"));
    for (word, may_read) in readable_words(world, worker, &said) {
        assert!(
            may_read || sent.contains(&word),
            "{} was told of {word}",
            WORKERS[worker].0
        );
    }
}

fn check_answer(world: &World, worker: usize, answer: Result<Answer, Status>) {
    let expected = &world.expected;
    let answer = match answer {
        Ok(answer) => answer,
        Err(refused) => {
            let detail = worker::Refusal::from_status(&refused).unwrap();
            let Expected::Refused(reasons) = expected else {
                panic!("{refused:?} and not {expected:?}");
            };
            assert!(
                reasons.contains(&detail.reason()),
                "{refused:?} and not for {reasons:?}"
            );
            assert_eq!(refused.code(), code_of(detail.reason()));
            return;
        }
    };
    if let Some(lost) = answer.lost() {
        assert_eq!(*expected, Expected::Lost);
        let claim = world.latest_claim(worker).unwrap();
        let end = End::Lost(lost.end());
        assert_eq!((lost.id, Some(end)), (claim.task, claim.end));
        return;
    }
    assert!(expected.is_accepted(), "accepted: {answer:?}");
    match answer {
        Answer::Next(next) => check_next(world, *next),
        Answer::CheckIn(standing) => {
            let held = world.held_claim(worker).map(|claim| claim.task);
            let lost = standing.last_held.map(|it| (it.id, it.end()));
            assert_eq!(standing.held.map(|it| it.id), held);
            assert_eq!(lost, world.last_lost(worker));
        }
        Answer::Wait(_) => {
            let Expected::StopsWaiting(ends) = expected else {
                panic!("{expected:?}");
            };
            check_wait(world, worker, ends, Ok(answer));
        }
        Answer::Tasks(listed) => {
            let of_project = world.ids().filter(|&id| world.may_read_task(worker, id));
            let ids: Vec<_> = listed.tasks.iter().map(|task| task.id).collect();
            assert_eq!(ids, of_project.collect::<Vec<_>>());
            listed.tasks.iter().for_each(|it| check_summary(world, it));
        }
        Answer::Task(read) => {
            let summary = read.task.unwrap().summary.unwrap();
            check_summary(world, &summary);
            let on_it = world.attachments.iter().filter(|it| it.task == summary.id);
            let on_it = on_it.filter(|it| world.may_read(worker, it));
            let expected: Vec<_> = on_it.map(|it| it.id).collect();
            read.attachments
                .iter()
                .for_each(|it| check_attachment(world, it));
            let listed: Vec<_> = read.attachments.iter().map(|it| it.id).collect();
            assert_eq!(listed, expected);
            let held = world.held_claim(worker).unwrap();
            assert_eq!(read.is_held_by_caller, held.task == summary.id);
        }
        Answer::Attachment(read) => {
            let it = read.attachment.unwrap();
            check_attachment(world, &it);
            assert_eq!(read.text, world.attachment(it.id).unwrap().text);
        }
        Answer::Added(added) => {
            assert_eq!(*expected, Expected::Attachment(added.attachment_id));
        }
        Answer::Other(said, _) => assert_eq!(*expected, Expected::Answered, "{said}"),
    }
}

fn code_of(reason: RefusalReason) -> Code {
    match reason {
        RefusalReason::Field
        | RefusalReason::CommitNotTaken
        | RefusalReason::NoChanges
        | RefusalReason::ChangesNotTaken => Code::InvalidArgument,
        RefusalReason::NotAllowed => Code::PermissionDenied,
        RefusalReason::NotFetched => Code::Unavailable,
        RefusalReason::TooManyChanges => Code::ResourceExhausted,
        _ => Code::FailedPrecondition,
    }
}

fn columns_of_a_claim(request: &Request, is_accepted: bool) -> Vec<&'static str> {
    let mut allowed = match request {
        Request::ConfirmStart(_) if is_accepted => vec!["start_confirmed_at_ms"],
        Request::NextTask(_) => vec!["asked_again_at_ms"],
        Request::Implement(_) | Request::Report(_) => vec!["fetched_bytes", "has_fetched"],
        _ => vec![],
    };
    if is_accepted && matches!(request, Request::Opened(_) | Request::Report(_)) {
        allowed.extend(["ended_at_ms", "tidied_at_ms"]);
    }
    allowed
}

fn attachment_after(count: usize) -> i64 {
    i64::try_from(count).unwrap() + 1
}

fn as_sent(answer: &Result<Answer, Status>) -> String {
    match answer {
        Ok(answer) => format!("{answer:?}"),
        Err(status) => {
            let (code, message) = (status.code(), status.message());
            let details = status.details();
            format!("{code:?} {message} {details:?} {:?}", status.metadata())
        }
    }
}

fn readable_words(world: &World, worker: usize, said: &str) -> Vec<(String, bool)> {
    let is_of_a_word = |letter: char| letter.is_ascii_alphanumeric() || letter == '-';
    let words = said.split(|letter| !is_of_a_word(letter));
    let mut found = vec![];
    let mut previous = "";
    for word in words {
        let mut parts = word.split('-');
        let kind = parts.next().unwrap_or_default();
        let named = parts.find_map(|part| part.strip_prefix('t')?.parse::<i64>().ok());
        let is_latest = |id| world.latest_claim(worker).is_some_and(|it| it.task == id);
        let may_read = match (kind, named) {
            (_, Some(0)) => None,
            ("host", Some(id)) => Some(world.may_read_task(worker, id) || is_latest(id)),
            ("worker", Some(id)) => Some(world.may_read_words_of_workers_on(worker, id)),
            ("public", Some(id)) => Some(may_read_public(world, worker, id)),
            ("secret", Some(_)) => Some(false),
            _ if previous == "pull" => {
                let number: Option<i64> = word.parse().ok();
                number.map(|number| may_read_public(world, worker, number / 1000))
            }
            _ => None,
        };
        found.extend(may_read.map(|may_read| (word.to_owned(), may_read)));
        previous = word;
    }
    found
}

fn may_read_public(world: &World, worker: usize, id: i64) -> bool {
    world.may_read_words_of_workers_on(worker, id)
        || (world.is_complete(id) && world.may_read_task(worker, id))
}

fn check_summary(world: &World, summary: &TaskSummary) {
    let id = summary.id;
    let task = world.task(id).unwrap();
    let new = &task.new;
    let holder = world.claim_on(id).map(|claim| WORKERS[claim.worker].0);
    let expected = TaskSummary {
        id,
        kind: new.kind.into(),
        title: host_words(new.project, id),
        ticket: None,
        is_part_of_ticket: false,
        minimum_risk: new.minimum_risk.map(Into::into),
        priority: worker::Priority::from_str_name(new.priority.as_str_name())
            .unwrap()
            .into(),
        depends_on: new.depends_on.clone(),
        state: world.state(id).into(),
        holder: holder.map(Into::into),
        repository: new.repository.map(|it| REPOSITORIES[it].into()),
        pull_requests: task.pull_requests.clone(),
        is_rejected: task.is_rejected,
    };
    assert_eq!(*summary, expected);
}

fn check_dependency(world: &World, dependency: &Dependency) -> i64 {
    let summary = dependency.task.as_ref().unwrap();
    check_summary(world, summary);
    let expected = world.task(summary.id).unwrap().report.as_ref();
    let report = dependency.report.as_ref();
    if let Some(report) = report {
        check_attachment(world, report);
    }
    assert_eq!(
        report.map(|it| it.id),
        expected.map(|report| report.attachment)
    );
    assert_eq!(
        (&dependency.report_commit, &dependency.report_branch),
        expected.map_or((&None, &None), |report| (&report.commit, &report.branch))
    );
    summary.id
}

fn check_attachment(world: &World, it: &worker::Attachment) {
    let expected = world.attachment(it.id).unwrap();
    let writer = expected.claim.map(|it| WORKERS[world.claims[it].worker].0);
    assert_eq!(it.task_id, expected.task);
    assert_eq!(it.label(), expected.label);
    assert_eq!(it.worker.as_deref(), writer);
    assert_eq!(it.change, expected.change);
}

fn check_standing(claim: &Claim, changes: &[worker::Change]) {
    let expected: Vec<_> = claim.changes.iter().map(|change| &change.key).collect();
    let keys: Vec<_> = changes.iter().map(|change| &change.key).collect();
    assert_eq!(keys, expected);
    for (position, (expected, change)) in claim.changes.iter().zip(changes).enumerate() {
        let stage = claim.due(position).map(|due| match due {
            Due::Implement => Stage::Implement,
            Due::Checks => Stage::Checks,
            Due::SelfReview => Stage::SelfReview,
        });
        let is_due_again = expected.built.is_some() && stage == Some(Stage::Implement);
        let required: Vec<_> = change.required_reviews().collect();
        assert_eq!(change.head.as_deref(), expected.head());
        assert_eq!(change.is_due_again, is_due_again, "{change:?}");
        assert_eq!(change.stage.map(|_| change.stage()), stage, "{change:?}");
        assert_eq!(required, expected.required_reviewers());
    }
}

fn check_next(world: &World, next: NextTaskResponse) {
    let (held, is_newly_claimed) = match next.answer.unwrap() {
        Next::None(_) => return assert_eq!(world.expected, Expected::HoldsNothing),
        Next::NewlyClaimed(held) => (held, true),
        Next::Resumed(held) => (held, false),
    };
    let summary = held.task.unwrap().summary.unwrap();
    let expected = Expected::Holds {
        task: summary.id,
        is_newly_claimed,
    };
    assert_eq!(expected, world.expected);
    check_summary(world, &summary);
    let claim = world.claim_on(summary.id).unwrap();
    check_standing(claim, &held.changes);
    assert_eq!(held.is_stuck, claim.is_stuck());
    let feedback = held.sent_back.map(|it| it.feedback_attachment_id);
    assert_eq!(feedback, claim.sent_back.as_ref().map(|it| it.feedback));
    assert_eq!(held.approval, approval_of(world, claim));
    assert_eq!(held.was_approval_dropped, claim.was_approval_dropped);
    let dependencies = held.dependencies.iter();
    let ids: Vec<_> = dependencies.map(|it| check_dependency(world, it)).collect();
    assert_eq!(ids, summary.depends_on);
}

fn approval_of(world: &World, claim: &Claim) -> Option<Approval> {
    let commits = claim.approved()?.iter();
    let commits = commits.map(|(change, commit)| ApprovedCommit {
        change: change.clone(),
        commit: commit.clone(),
    });
    let mut commits: Vec<_> = commits.collect();
    commits.sort_by_key(|approved| {
        let mut changes = claim.changes.iter();
        changes.position(|change| change.key == approved.change)
    });
    Some(Approval {
        commits,
        unread_attachment_ids: world.every_unread(claim).collect(),
    })
}

fn check_wait(world: &World, worker: usize, ends: &[WaitEnds], ended: Result<Answer, Status>) {
    let ended = match ended {
        Err(refused) => panic!("{refused:?}"),
        Ok(Answer::Wait(answer)) => {
            if let Some(lost) = &answer.no_longer_held {
                let claim = world.latest_claim(worker).unwrap();
                let end = End::Lost(lost.end());
                assert_eq!((claim.task, claim.end), (lost.id, Some(end)));
            }
            if answer.end() == WaitEnd::Approved {
                let claim = world.latest_claim(worker).unwrap();
                assert_eq!(answer.approval, approval_of(world, claim));
            } else {
                assert_eq!(answer.approval, None);
            }
            let id = answer.attachment_id.unwrap_or_default();
            match answer.end() {
                WaitEnd::Unspecified => WaitEnds::Lost,
                WaitEnd::NothingYet => WaitEnds::NothingYet,
                WaitEnd::NotWaiting => WaitEnds::NotWaiting,
                WaitEnd::AttachmentAdded => WaitEnds::Attachment(id),
                WaitEnd::SentBack => WaitEnds::SentBack(id),
                WaitEnd::Approved => WaitEnds::Approved,
            }
        }
        Ok(answer) => panic!("{answer:?}"),
    };
    assert!(ends.contains(&ended), "{ended:?} and not one of {ends:?}");
}

impl StateMachineTest for Driven {
    type SystemUnderTest = Self;
    type Reference = Workers;

    fn init_test(world: &World) -> Self {
        let runtime = Builder::new_current_thread().enable_all().build().unwrap();
        let directory = tempfile::tempdir().unwrap();
        make_checkouts(directory.path());
        let (time, clock) = Clock::set_at(Timestamp::constant(1, 0));
        let (running, stopped) = watch::channel(());
        let (served, callers) =
            runtime.block_on(Self::start(world, clock, directory.path(), stopped));
        let pool = served.coordinator.store.pool();
        let tables = runtime.block_on(Tables::of(pool));
        let rows = runtime.block_on(tables.rows(pool));
        Self {
            files: Self::files_now(directory.path()),
            runtime: Rc::new(runtime),
            time,
            served,
            directory,
            callers,
            before: world.clone(),
            tables,
            rows,
            waits: BTreeMap::new(),
            _running: running,
        }
    }

    fn apply(mut driven: Self, world: &World, step: Step) -> Self {
        let runtime = Rc::clone(&driven.runtime);
        runtime.block_on(driven.step(world, &step));
        driven
    }

    fn teardown(driven: Self, _: World) {
        let runtime = Rc::clone(&driven.runtime);
        runtime.block_on(driven.check_held_waits(20));
    }
}
