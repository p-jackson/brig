use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use brig_coordinator::{Clock, ClockHands, Coordinator, Door, Paths};
use brig_domain::{NewApproval, TaskId, UsageRow, WorkerRemoval};
use brig_proto::host::{NewTask, TaskKind};
use brig_proto::worker::{
    ChangeValues, ChecksResult, JudgementCall, JudgementCallKind, OpenedChange, PlannedChange,
    Recommendation, ReviewResult, Reviewer, RiskLevel,
};
use jiff::Timestamp;

use crate::all_tasks::a_sandbox_commits;
use crate::checkout::{commit, head};
use crate::scenario::{LiveWorker, add_task, build_while_it_runs, live_worker, register_a_fixture};
use crate::usage::{export_of, request};
use crate::worker::CallingWorker;

const MINUTE: Duration = Duration::from_secs(60);
const START: &str = "2026-12-28T12:00:00Z";
const STARTED_AGAIN: &str = "2026-12-28T12:31:00Z";
const REPOSITORY: &str = "brig";
const API: &str = "api";
const PAGE: &str = "page";
const AGE: &str = "age";
const LIMIT: &str = "limit";

struct Time {
    hands: ClockHands,
    now: Timestamp,
}

impl Time {
    fn starting_at(start: &str) -> Result<(Self, Clock)> {
        let now = start.parse()?;
        let (hands, clock) = Clock::set_at(now);
        Ok((Self { hands, now }, clock))
    }

    fn pass_a_minute(&mut self) {
        self.pass(MINUTE);
    }

    fn pass(&mut self, time: Duration) {
        self.hands.pass(time);
        self.now += time;
    }
}

struct AtWork {
    time: Time,
    calls: CallingWorker,
    requests: u32,
}

impl AtWork {
    async fn begin(time: Time, worker: &LiveWorker, requests: u32) -> Result<Self> {
        let mut calls = CallingWorker::connect(worker).await?;
        calls.exports_usage(export_of(&[])).await?;
        Ok(Self {
            time,
            calls,
            requests,
        })
    }

    async fn asks(&mut self, skill: Option<&str>) -> Result<()> {
        self.asks_for(|row| row.skill_name = skill.map(Into::into))
            .await
    }

    async fn asks_for(&mut self, describe: impl FnOnce(&mut UsageRow)) -> Result<()> {
        self.time.pass_a_minute();
        self.answered(describe).await
    }

    async fn still_answers_after_its_call(&mut self) -> Result<()> {
        self.time.pass(Duration::from_millis(100));
        self.answered(|_| ()).await
    }

    async fn answered(&mut self, describe: impl FnOnce(&mut UsageRow)) -> Result<()> {
        self.requests += 1;
        let mut row = request(&format!("req_{:02}", self.requests), self.time.now);
        row.output_tokens += self.requests;
        row.estimate_usd_micros += self.requests;
        describe(&mut row);
        self.calls.exports_usage(export_of(&[row])).await?;
        self.time.pass_a_minute();
        Ok(())
    }
}

struct Home<'a> {
    coordinator: &'a Arc<Coordinator>,
    sandbox: PathBuf,
    base: String,
}

pub fn usage_by_stage(paths: &Paths) -> Result<()> {
    let (time, clock) = Time::starting_at(START)?;
    let mut left_behind = None;
    build_while_it_runs(paths, clock, async |coordinator| {
        left_behind = Some(until_it_stops(coordinator, paths, time).await?);
        Ok(())
    })?;
    let (worker, task) = left_behind.context("no Worker holds the Task")?;
    let (time, clock) = Time::starting_at(STARTED_AGAIN)?;
    build_while_it_runs(paths, clock, async |coordinator| {
        let files = paths.config_file();
        let home = Home {
            coordinator,
            sandbox: files.with_file_name("sandboxes").join(&worker.name),
            base: head(&files.with_file_name("checkouts").join(REPOSITORY))?,
        };
        let mut ada = AtWork::begin(time, &worker, 5).await?;
        let built = home.builds_the_api(&mut ada, task).await?;
        let built = home.builds_the_page(&mut ada, task, built).await?;
        home.opens(&mut ada, task, &built).await?;
        let time = reports(coordinator, ada.time).await?;
        let mut ada = AtWork::begin(time, &worker, 60).await?;
        home.opens_unread(&mut ada).await?;
        home.may_open(&mut ada, LIMIT).await?;
        Ok(())
    })
}

async fn until_it_stops(
    coordinator: &Arc<Coordinator>,
    paths: &Paths,
    time: Time,
) -> Result<(LiveWorker, i64)> {
    coordinator
        .create_project(&"web".parse()?, Door::Socket)
        .await?;
    let repository = register_a_fixture(coordinator, paths, REPOSITORY).await?;
    let task = NewTask {
        project: "web".into(),
        kind: TaskKind::PullRequest.into(),
        repository: Some(REPOSITORY.into()),
        title: "Cache the answers".into(),
        description: Some("- For a minute".into()),
        ..Default::default()
    };
    let task = add_task(coordinator, task).await?;

    let first = live_worker(coordinator, "ada", Some(repository.clone())).await?;
    let mut ada = AtWork::begin(time, &first, 0).await?;
    ada.asks_for(|row| {
        row.effort = None;
        row.source = "quota_check".into();
    })
    .await?;
    ada.calls.takes_a_task().await?;
    ada.asks(Some("brig-work")).await?;
    ada.calls.plans(task, &[API]).await?;
    ada.asks(None).await?;
    let removal = WorkerRemoval {
        name: "ada".parse()?,
        is_forced: true,
        id: Some(first.id),
    };
    coordinator.remove_worker(removal, Door::Socket).await?;
    coordinator.free_worker_name(first.id).await?;

    let again = live_worker(coordinator, "ada", Some(repository)).await?;
    again.leaves_its_access(paths)?;
    let mut ada = AtWork::begin(ada.time, &again, ada.requests).await?;
    ada.calls.takes_a_task().await?;
    ada.asks(Some("brig-work")).await?;
    let changes = [
        (API, RiskLevel::Medium, false),
        (PAGE, RiskLevel::Low, true),
    ];
    let changes = changes.map(|(key, risk_level, touches_interface)| PlannedChange {
        key: key.into(),
        values: Some(ChangeValues {
            risk_level: risk_level.into(),
            touches_interface,
            judgement_calls: vec![JudgementCall {
                kind: JudgementCallKind::Design.into(),
                chosen: "One table for every answer".into(),
                rejected: "A table for each kind".into(),
            }],
            ..Default::default()
        }),
    });
    ada.calls.plans_changes(task, changes.into()).await?;
    ada.asks(None).await?;
    Ok((again, task))
}

impl Home<'_> {
    async fn builds_the_api(&self, ada: &mut AtWork, task: i64) -> Result<String> {
        let checkouts = self.sandbox.parent().context("it is in a directory")?;
        let checkout = checkouts.with_file_name("checkouts").join(REPOSITORY);
        let first_try = a_sandbox_commits(&checkout, checkouts, "ada")?;
        let base = Some(&*self.base);
        ada.asks(None).await?;
        ada.calls.implements(task, API, base, &first_try).await?;
        ada.asks(None).await?;
        let fail = ChecksResult::Fail;
        ada.calls.checks(task, API, &first_try, fail).await?;
        let built = commit(&self.sandbox, &[("api.txt", "answers\n")])?;
        ada.asks(None).await?;
        ada.calls.implements(task, API, base, &built).await?;
        ada.asks(None).await?;
        let pass = ChecksResult::Pass;
        ada.calls.checks(task, API, &built, pass).await?;
        ada.asks(Some("brig-work")).await?;
        ada.asks(Some("code-review")).await?;
        ada.asks_for(|row| {
            row.skill_name = Some("security-review".into());
            row.agent_name = Some("general-purpose".into());
            row.source = "agent:builtin:general-purpose".into();
        })
        .await?;
        ada.asks(None).await?;
        let reviews = [
            (Reviewer::Code, ReviewResult::Pass),
            (Reviewer::Security, ReviewResult::Pass),
        ];
        ada.calls.reviews(task, API, &reviews).await?;
        Ok(built)
    }

    async fn builds_the_page(
        &self,
        ada: &mut AtWork,
        task: i64,
        api: String,
    ) -> Result<[(&'static str, String); 2]> {
        let built = commit(&self.sandbox, &[("page.txt", "a page\n")])?;
        ada.asks(None).await?;
        ada.calls.implements(task, PAGE, None, &built).await?;
        ada.asks(None).await?;
        let pass = ChecksResult::Pass;
        ada.calls.checks(task, PAGE, &built, pass).await?;
        ada.asks(Some("code-review")).await?;
        ada.asks(Some("brig-review-interface")).await?;
        let reviews = [
            (Reviewer::Code, ReviewResult::Pass),
            (Reviewer::Interface, ReviewResult::Pass),
        ];
        ada.calls.reviews(task, PAGE, &reviews).await?;
        Ok([(API, api), (PAGE, built)])
    }

    async fn opens(
        &self,
        ada: &mut AtWork,
        task: i64,
        built: &[(&'static str, String); 2],
    ) -> Result<()> {
        ada.asks(None).await?;
        let commits = built.each_ref().map(|(change, head)| (*change, &**head));
        let review_first = Recommendation::ReviewFirst;
        ada.calls.recommends(task, review_first, &commits).await?;
        ada.asks(None).await?;
        let verdict = self.coordinator.task(TaskId(task)).await?.verdict;
        let approval = NewApproval {
            task: TaskId(task),
            verdict: verdict.context("there is no Verdict")?.id,
        };
        self.coordinator.approve(&approval).await?;
        ada.asks(None).await?;
        ada.asks_for(|row| {
            row.model = "claude-haiku-4-5".into();
            row.effort = None;
            row.source = "generate_session_title".into();
        })
        .await?;
        let opened = (1..)
            .zip(commits)
            .map(|(number, (change, head))| OpenedChange {
                change: change.into(),
                url: format!("https://github.com/p-jackson/brig/pull/{number}"),
                branch: format!("cache/{change}"),
                head: head.into(),
            });
        ada.calls.opens(task, opened.collect()).await?;
        ada.asks(None).await
    }

    async fn may_open(&self, ada: &mut AtWork, change: &str) -> Result<(i64, String)> {
        let task = NewTask {
            project: "web".into(),
            kind: TaskKind::PullRequest.into(),
            repository: Some(REPOSITORY.into()),
            title: format!("Add the {change}"),
            description: Some("- To each answer".into()),
            ..Default::default()
        };
        let task = add_task(self.coordinator, task).await?;
        ada.calls.takes_a_task().await?;
        let nothing_to_review = PlannedChange {
            key: change.into(),
            values: Some(ChangeValues {
                risk_level: RiskLevel::Low.into(),
                ..Default::default()
            }),
        };
        ada.calls
            .plans_changes(task, vec![nothing_to_review])
            .await?;
        let built = commit(&self.sandbox, &[(change, "seconds\n")])?;
        let base = Some(&*self.base);
        ada.time.pass_a_minute();
        ada.calls.implements(task, change, base, &built).await?;
        ada.still_answers_after_its_call().await?;
        let pass = ChecksResult::Pass;
        ada.calls.checks(task, change, &built, pass).await?;
        let reviews = [(Reviewer::Code, ReviewResult::Pass)];
        ada.calls.reviews(task, change, &reviews).await?;
        let open = Recommendation::Open;
        ada.calls
            .recommends(task, open, &[(change, &built)])
            .await?;
        ada.asks(None).await?;
        Ok((task, built))
    }

    async fn opens_unread(&self, ada: &mut AtWork) -> Result<()> {
        let (task, built) = self.may_open(ada, AGE).await?;
        let opened = OpenedChange {
            change: AGE.into(),
            url: "https://github.com/p-jackson/brig/pull/3".into(),
            branch: "cache/age".into(),
            head: built,
        };
        ada.calls.opens(task, vec![opened]).await?;
        ada.still_answers_after_its_call().await?;
        ada.asks(None).await
    }
}

async fn reports(coordinator: &Arc<Coordinator>, time: Time) -> Result<Time> {
    coordinator
        .create_project(&"research".parse()?, Door::Socket)
        .await?;
    let task = NewTask {
        project: "research".into(),
        kind: TaskKind::Report.into(),
        title: "Look into caching".into(),
        description: Some("- What is there?".into()),
        ..Default::default()
    };
    let task = add_task(coordinator, task).await?;
    let grace = live_worker(coordinator, "grace", None).await?;
    let mut grace = AtWork::begin(time, &grace, 50).await?;
    grace.calls.takes_a_task().await?;
    grace.asks(Some("brig-work")).await?;
    grace.calls.plans(task, &[]).await?;
    grace.asks(None).await?;
    grace.calls.reports_what_it_planned(task).await?;
    Ok(grace.time)
}
