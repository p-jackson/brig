use std::sync::Arc;

use brig_domain::{
    AttachmentId, ChangeKey, CommitId, MatchedPath, MoveValues, NewMove, Progress, TaskId,
    VerdictId,
};
use brig_proto::worker::{self, Refusal, RefusalReason};

use crate::claims::WorkerCallError;
use crate::git::{FetchError, GitError, RegisteredCheckout};
use crate::store::Source;
use crate::to_its_end::ToItsEnd;
use crate::{Coordinator, Update};

pub enum Begun {
    Accepted(Implemented),
    ToFetch(ToFetch),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierBuild {
    pub change: ChangeKey,
    pub base: CommitId,
    pub head: CommitId,
}

pub struct ToFetch {
    pub feedback: Option<AttachmentId>,
    pub verdict: Option<VerdictId>,
    pub source: Source,
    pub base: CommitId,
    pub is_lowest: bool,
    pub builds_of_others: Vec<EarlierBuild>,
    pub accepted_next: Vec<worker::Move>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Implemented {
    pub base: CommitId,
    pub progress: Progress,
    pub watched_paths: Vec<MatchedPath>,
}

impl Coordinator {
    pub(crate) async fn implement(
        self: &Arc<Self>,
        worker: i64,
        made: NewMove,
    ) -> Result<Implemented, WorkerCallError> {
        self.to_its_end(move |coordinator| async move {
            let task = made.task;
            let implemented = Box::pin(coordinator.fetch_and_accept(worker, made));
            let implemented = coordinator.answer(worker, implemented).await?;
            coordinator.let_waits_look_again();
            coordinator.tell(Update::Task(task));
            Ok(implemented)
        })
        .await
    }
}

impl ToItsEnd {
    async fn fetch_and_accept(
        &self,
        worker: i64,
        made: NewMove,
    ) -> Result<Implemented, WorkerCallError> {
        let task = made.task;
        let earlier = self.fetches.what_is_fetched_is_done_with(worker);
        if self.while_awaited(earlier).await.is_none() {
            return Err(RefusalReason::NotFetched.into());
        }
        let begun = self.store.begin_implement(worker, &made, self.clock.now());
        let found = match begun.await? {
            Begun::Accepted(implemented) => return Ok(implemented),
            Begun::ToFetch(found) => found,
        };
        let MoveValues::Implement(built) = &made.values else {
            return Err(RefusalReason::MoveOutOfOrder.into());
        };
        let (change, head) = (built.change.clone(), built.head.clone());
        let Some(alone) = self.fetches.begin(worker) else {
            let reason = RefusalReason::NotFetched;
            return Err(refused(task, reason, &found.accepted_next));
        };
        let checkout = RegisteredCheckout::at(&self.clock, &found.source.checkout);
        let (base, builds) = (&found.base, &found.builds_of_others[..]);
        let not_below = if found.is_lowest { builds } else { &[] };
        let fetched = checkout.fetch(
            &found.source.worker_name,
            task,
            base,
            &head,
            found.source.room,
            not_below,
        );
        let refusing = |refusal: Refusal| {
            let refusal = refusal.accepting(found.accepted_next.iter().copied());
            WorkerCallError::from(refusal).about(task)
        };
        let Some(fetched) = self.while_awaited(fetched).await else {
            return Err(refusing(RefusalReason::NotFetched.into()));
        };
        let fetched = fetched.map_err(|error| match error {
            FetchError::BaseHoldsAnotherChange(other) => refusing(base_holds(&other, builds)),
            error => refusing(reason_for(task, &error).into()),
        })?;
        alone.is_fetched();
        let (claim, bytes) = (found.source.claim, fetched.head.bytes);
        self.store.count_fetched(claim, bytes).await?;
        let let_out = fetched.head.let_out();
        let packs = let_out.map_err(|error| refusing(not_fetched(task, &error).into()))?;
        self.store.record_packs(claim, &packs).await?;
        let keep = checkout.keep(task, change.as_str(), &head);
        let at = self.clock.now();
        let store = &self.store;
        Box::pin(store.finish_implement(worker, &made, &found, &fetched, at, keep)).await
    }
}

pub fn refused(
    task: TaskId,
    reason: RefusalReason,
    accepted_next: &[worker::Move],
) -> WorkerCallError {
    let refusal = Refusal::from(reason).accepting(accepted_next.iter().copied());
    WorkerCallError::from(refusal).about(task)
}

pub fn base_holds(held: &EarlierBuild, builds: &[EarlierBuild]) -> Refusal {
    let refusal = Refusal::from(RefusalReason::BaseHoldsAnotherChange).naming("base");
    let refusal = refusal.of_change(held.change.as_str());
    refusal.with_base(base_below(&held.base, builds).as_str())
}

pub fn base_below<'a>(base: &'a CommitId, builds: &'a [EarlierBuild]) -> &'a CommitId {
    let mut left: Vec<_> = builds.iter().collect();
    let mut base = base;
    while let Some(ends_there) = left.iter().position(|build| build.head == *base) {
        base = &left.remove(ends_there).base;
    }
    base
}

pub fn reason_for(task: TaskId, error: &FetchError) -> RefusalReason {
    match error {
        FetchError::HeadNotACommit => RefusalReason::HeadNotACommit,
        FetchError::BaseNotAnAncestor => RefusalReason::BaseNotAnAncestor,
        FetchError::BaseHoldsAnotherChange(_) => RefusalReason::BaseHoldsAnotherChange,
        FetchError::TooLarge => RefusalReason::ChangeTooLarge,
        FetchError::TooManyBytes => RefusalReason::TooManyBytes,
        FetchError::Git(error) => not_fetched(task, error),
    }
}

pub fn not_fetched(task: TaskId, error: &GitError) -> RefusalReason {
    tracing::warn!(%task, %error, "could not fetch a commit from its Worker");
    RefusalReason::NotFetched
}

#[cfg(test)]
pub mod tests {
    use std::collections::BTreeSet;
    use std::env;
    use std::fmt::Write;
    use std::fs::{self, File, Permissions};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::time::Duration;

    use brig_domain::{AttachmentLabel, Move, RepositoryEdit, Stage, TaskState, WorkerRemoval};
    use brig_proto::host::edit_repository_request::WatchedPathEdit;
    use brig_proto::host::{self, EditRepositoryRequest, Priority, RemoveWorkerRequest, TaskKind};
    use brig_proto::worker::{self, ImplementRequest};
    use tempfile::TempDir;
    use tokio::task::yield_now;
    use tokio::time::timeout;

    use super::*;
    use crate::attachments::tests::attach;
    use crate::claims::tests::{
        add_in, cancel, hand_in_a_report, live_in, next, out_of_order, reason, release, served,
        served_as, standing, start,
    };
    use crate::declarations::tests::{declare, plan, planned};
    use crate::git::{LONGEST_FETCH, MOST_FETCHED_FOR_A_CLAIM};
    use crate::moves::tests::PASS;
    use crate::server::tests::{Served, register_repository};
    use crate::{ChangeSize, Clock, Config, Door, ImplementedChange};

    const SETTINGS_OF_ALL: &str = "GIT_CONFIG_GLOBAL";
    const RUNS_AGAIN: &str = "BRIG_TEST_RUNS_AGAIN";
    const NOWHERE: &str = "0000000000000000000000000000000000000000";

    pub struct Building {
        pub served: Served,
        pub directory: TempDir,
        pub worker: i64,
        pub task: i64,
        pub start: String,
    }

    pub fn write_program(path: &Path, text: &str) {
        let by_another_process = r#"printf %s "$1" > "$0" && chmod 755 "$0""#;
        let written = Command::new("sh")
            .args(["-c", by_another_process])
            .arg(path)
            .arg(text)
            .status();
        assert!(written.unwrap().success());
    }

    pub fn git(directory: &Path, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(directory)
            .args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com"])
            .args(["-c", "maintenance.auto=false"])
            .args(arguments)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{arguments:?}: {said}");
        String::from_utf8(output.stdout).unwrap().trim_end().into()
    }

    impl Building {
        pub async fn planning(clock: Clock, changes: &[&str]) -> Self {
            Self::configured(clock, Config::default(), changes).await
        }

        pub async fn configured(clock: Clock, config: Config, changes: &[&str]) -> Self {
            let served = served_as(clock, config).await;
            Self::a_task_of(served, TaskKind::PullRequest, changes).await
        }

        pub async fn a_report() -> Self {
            Self::a_report_at(Clock::system()).await
        }

        pub async fn a_report_at(clock: Clock) -> Self {
            Self::a_task_of(served(clock).await, TaskKind::Report, &[]).await
        }

        async fn a_task_of(served: Served, kind: TaskKind, changes: &[&str]) -> Self {
            let coordinator = &served.coordinator;
            register_repository(coordinator, "brig").await;
            let directory = tempfile::tempdir().unwrap();
            let checkout = directory.path().join("checkout");
            fs::create_dir(&checkout).unwrap();
            git(&checkout, &["init", "--quiet", "--initial-branch", "main"]);
            fs::write(checkout.join("README.md"), "Start\n").unwrap();
            git(&checkout, &["add", "."]);
            git(&checkout, &["commit", "--quiet", "--message", "Start"]);
            git(
                directory.path(),
                &["clone", "--quiet", "checkout", "sandbox"],
            );
            sqlx::query("UPDATE repositories SET path = ?1")
                .bind(checkout.to_str().unwrap())
                .execute(coordinator.store.pool())
                .await
                .unwrap();
            let task = add_in(coordinator, "brig", kind, Priority::Normal);
            let task = task.await;
            let worker = live_in(coordinator, "ada", "brig").await;
            let building = Self {
                start: git(&checkout, &["rev-parse", "HEAD"]),
                served,
                directory,
                worker,
                task,
            };
            git(
                &checkout,
                &["config", "remote.sandbox-brig-ada.url", "/workspace"],
            );
            building.sandbox_runs("shift; exec git upload-pack \"$SANDBOX\"");
            building.begin(changes).await;
            building
        }

        pub async fn of(changes: &[&str]) -> Self {
            Self::planning(Clock::system(), changes).await
        }

        async fn begin(&self, changes: &[&str]) {
            assert_eq!(start(self.coordinator(), self.worker).await, self.task);
            self.plans(changes).await;
        }

        pub async fn plans(&self, changes: &[&str]) {
            let attached = self.attach(AttachmentLabel::Plan).await;
            let changes = changes
                .iter()
                .map(|key| planned(key, worker::RiskLevel::Low));
            let made = plan(self.task, attached, changes.collect());
            let accepted = self.coordinator().make_move(self.worker, made);
            accepted.await.unwrap();
        }

        pub fn coordinator(&self) -> &Arc<Coordinator> {
            &self.served.coordinator
        }

        pub fn checkout(&self) -> PathBuf {
            self.directory.path().join("checkout")
        }

        pub fn sandbox(&self) -> PathBuf {
            self.directory.path().join("sandbox")
        }

        pub fn sandbox_runs(&self, script: &str) {
            let (program, sandbox) = (self.directory.path().join("sbx"), self.sandbox());
            let (here, sandbox) = (self.directory.path().display(), sandbox.display());
            let script = format!("#!/bin/sh\nHERE='{here}'\nSANDBOX='{sandbox}'\n{script}\n");
            write_program(&program, &script);
            let upload = format!("{} upload", program.display());
            let setting = "remote.sandbox-brig-ada.uploadpack";
            git(&self.checkout(), &["config", setting, &upload]);
        }

        pub fn commits(&self, files: &[(&str, &str)]) -> String {
            for (name, text) in files {
                let file = self.sandbox().join(name);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, text).unwrap();
            }
            self.commits_all()
        }

        fn commits_all(&self) -> String {
            git(&self.sandbox(), &["add", "--all"]);
            let commit = ["commit", "--quiet", "--allow-empty", "--message", "Change"];
            git(&self.sandbox(), &commit);
            git(&self.sandbox(), &["rev-parse", "HEAD"])
        }

        pub async fn attach(&self, label: AttachmentLabel) -> i64 {
            let sql = "SELECT count(*) FROM attachments";
            let count = sqlx::query_scalar::<_, i64>(sql);
            let count = count.fetch_one(self.coordinator().store.pool()).await;
            let text = format!("- Text {}", count.unwrap());
            let added = attach(self.coordinator(), self.worker, self.task, label, &text);
            added.await.unwrap()
        }

        pub fn made(&self, change: &str, base: Option<&str>, head: &str, evidence: i64) -> NewMove {
            let request = ImplementRequest {
                task_id: self.task,
                change: change.into(),
                base: base.map(Into::into),
                head: head.into(),
                evidence_attachment_id: evidence,
            };
            request.try_into().unwrap()
        }

        pub async fn implement(
            &self,
            change: &str,
            base: Option<&str>,
            head: &str,
        ) -> Result<Implemented, WorkerCallError> {
            let evidence = self.attach(AttachmentLabel::Evidence).await;
            let made = self.made(change, base, head, evidence);
            self.coordinator().implement(self.worker, made).await
        }

        pub async fn implement_first(&self, head: &str) -> Result<Implemented, WorkerCallError> {
            self.implement("schema", Some(&self.start), head).await
        }

        async fn matched_in(&self, head: &str) -> Vec<(String, Vec<String>)> {
            let implemented = self.implement_first(head).await.unwrap();
            files_of(&implemented.watched_paths)
        }

        async fn changes(&self) -> Vec<Option<ImplementedChange>> {
            let task = self.coordinator().task(TaskId(self.task)).await.unwrap();
            let changes = task.changes.into_iter();
            changes.map(|change| change.implemented).collect()
        }

        async fn fingerprint(&self) -> String {
            let sql = "SELECT fingerprint FROM changes WHERE key = 'schema'
                       ORDER BY claim_id DESC LIMIT 1";
            let pool = self.coordinator().store.pool();
            sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
        }

        pub fn refs(&self) -> Vec<String> {
            let format = "--format=%(refname) %(objectname)";
            let refs = git(&self.checkout(), &["for-each-ref", format]);
            refs.lines()
                .filter(|line| !line.starts_with("refs/heads/main "))
                .map(Into::into)
                .collect()
        }

        pub fn objects_of_failed_fetches(&self) -> usize {
            let entries = fs::read_dir(self.checkout().join(".git/objects")).unwrap();
            let names = entries.map(|entry| entry.unwrap().file_name());
            names.filter(|name| name.len() > 4).count()
        }

        async fn watch(&self, edit: WatchedPathEdit) {
            let request = EditRepositoryRequest {
                name: "brig".into(),
                watched_path_edit: Some(edit),
                ..Default::default()
            };
            let edit = RepositoryEdit::try_from(request).unwrap();
            let edited = self.coordinator().edit_repository(&edit, Door::Socket);
            edited.await.unwrap();
        }

        async fn add_pattern(&self, pattern: &str) {
            self.watches(pattern, "Mine").await;
        }

        pub async fn watches(&self, pattern: &str, label: &str) {
            let (pattern, label) = (pattern.into(), label.into());
            let path = host::WatchedPath { pattern, label };
            self.watch(WatchedPathEdit::Add(path)).await;
        }
    }

    fn files_of(paths: &[MatchedPath]) -> Vec<(String, Vec<String>)> {
        let paths = paths.iter();
        let paths = paths.map(|path| (path.pattern.clone(), path.files.clone()));
        paths.collect()
    }

    fn found(pattern: &str, files: &[&str]) -> (String, Vec<String>) {
        let files = files.iter().map(|&file| file.into());
        (pattern.into(), files.collect())
    }

    fn names(text: &str) -> Vec<String> {
        text.lines().map(Into::into).collect()
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it waits for processes, which take no time from the Clock"
    )]
    pub async fn until(is_so: impl Fn() -> bool) {
        let waited = timeout(Duration::from_secs(20), async {
            while !is_so() {
                yield_now().await;
            }
        });
        waited.await.unwrap();
    }

    pub fn is_alive(process: &str) -> bool {
        Command::new("kill")
            .args(["-0", process])
            .status()
            .unwrap()
            .success()
    }

    #[tokio::test]
    async fn an_implement_move_fetches_the_head_and_nothing_else_of_the_sandbox() {
        let building = Building::of(&["schema", "api"]).await;
        let head = building.commits(&[("src/a.rs", "a\n"), (".envrc", "use flake\n")]);
        let sandbox = building.sandbox();
        git(&sandbox, &["tag", "v1"]);
        git(&sandbox, &["tag", "--annotate", "v2", "--message", "Two"]);
        git(&sandbox, &["branch", "other"]);

        let implemented = building.implement_first(&head).await.unwrap();
        assert_eq!(implemented.base.as_str(), building.start);
        assert_eq!(implemented.progress.change.unwrap().as_str(), "schema");
        let expected = vec![MatchedPath {
            pattern: ".envrc".into(),
            label: "Scripts that run unasked".into(),
            files: vec![".envrc".into()],
            matches: 1,
        }];
        assert_eq!(implemented.watched_paths, expected);

        let hidden = format!("refs/brig/{}/schema {head}", building.task);
        assert_eq!(building.refs(), [hidden]);
        let checkout = building.checkout();
        assert_eq!(git(&checkout, &["status", "--porcelain", "--ignored"]), "");
        assert_eq!(git(&checkout, &["rev-parse", "HEAD"]), building.start);
        for left in ["FETCH_HEAD", "shallow", "ORIG_HEAD"] {
            assert!(!checkout.join(".git").join(left).exists(), "{left}");
        }
        assert_eq!(building.objects_of_failed_fetches(), 0);
        git(&checkout, &["fsck", "--strict"]);

        let shown = building.coordinator().task(TaskId(building.task)).await;
        let claim = shown.unwrap().summary.claim.unwrap();
        assert_eq!(claim.progress.stage, Some(Stage::Checks));
        assert_eq!(claim.progress.change.unwrap().as_str(), "schema");
        let schema = ImplementedChange {
            base: building.start.clone(),
            head,
            size: Some(ChangeSize {
                files: 2,
                files_not_counted: 0,
                lines_added: 2,
                lines_removed: 0,
            }),
            is_due_again: false,
            watched_paths: expected,
        };
        assert_eq!(building.changes().await, [Some(schema), None]);
    }

    #[tokio::test]
    async fn the_size_of_a_change_is_that_of_its_own_diff() {
        let building = Building::of(&["schema", "api"]).await;
        let size_of = async |position: usize| {
            let changes = building.changes().await;
            let size = changes[position].as_ref().and_then(|built| built.size);
            size.map(|size| {
                (
                    size.files,
                    size.files_not_counted,
                    size.lines_added,
                    size.lines_removed,
                )
            })
        };
        assert_eq!(size_of(0).await, None);
        let schema = building.commits(&[
            ("README.md", "Another\nstart\n"),
            ("one\t2\t3", "1\n2\n3\n"),
            ("image.png", "\0\u{1}\0"),
        ]);
        building.implement_first(&schema).await.unwrap();
        assert_eq!(size_of(0).await, Some((3, 1, 5, 1)));

        fs::remove_file(building.sandbox().join("one\t2\t3")).unwrap();
        let api = building.commits_all();
        building.implement("api", None, &api).await.unwrap();
        assert_eq!(size_of(1).await, Some((1, 0, 0, 3)));
        assert_eq!(size_of(0).await, Some((3, 1, 5, 1)));

        let empty = building.commits_all();
        building.implement("api", None, &empty).await.unwrap();
        git(&building.sandbox(), &["revert", "--no-edit", &api]);
        let nothing = git(&building.sandbox(), &["rev-parse", "HEAD"]);
        building.implement("api", None, &nothing).await.unwrap();
        assert_eq!(size_of(1).await, Some((0, 0, 0, 0)));

        building.plans(&["schema"]).await;
        let cleared = "SELECT files_changed IS NULL AND lines_added IS NULL
                           AND lines_removed IS NULL AND files_not_counted IS NULL FROM changes WHERE key = 'api'";
        let cleared = sqlx::query_scalar::<_, bool>(cleared);
        let pool = building.coordinator().store.pool();
        assert!(cleared.fetch_one(pool).await.unwrap());
    }

    #[tokio::test]
    async fn the_same_move_made_again_is_answered_without_a_fetch() {
        let building = Building::of(&["schema", "api"]).await;
        let head = building.commits(&[(".envrc", "a\n")]);
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let start = building.start.clone();
        let made = building.made("schema", Some(&start), &head, evidence);
        let coordinator = building.coordinator();
        let first = coordinator.implement(building.worker, made.clone()).await;
        let first = first.unwrap();
        building.sandbox_runs("exit 1");
        let again = coordinator.implement(building.worker, made).await;
        assert_eq!(again.unwrap(), first);

        building.sandbox_runs("shift; exec git upload-pack \"$SANDBOX\"");
        let above = building.commits(&[("src/b.rs", "b\n")]);
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let made = building.made("api", None, &above, evidence);
        let first = coordinator.implement(building.worker, made.clone()).await;
        let first = first.unwrap();
        assert_eq!(first.base.as_str(), head);
        building.sandbox_runs("exit 1");
        let again = coordinator.implement(building.worker, made).await;
        assert_eq!(again.unwrap(), first);
        let moves = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM moves");
        let moves = moves.fetch_one(coordinator.store.pool()).await.unwrap();
        assert_eq!(moves, 3);
    }

    #[tokio::test]
    async fn a_change_is_built_on_the_recorded_head_of_the_one_below() {
        let building = Building::of(&["schema", "api", "web"]).await;
        let start = building.start.clone();
        let refused = building.implement("api", Some(&start), &start).await;
        let expected = RefusalReason::ChangeBelowNotImplemented;
        let accepted_next = vec![worker::Move::Implement];
        let refused = out_of_order(refused.map(drop));
        assert_eq!(refused, (expected, accepted_next));
        let refused = building.implement("schema", None, &start).await;
        assert_eq!(reason(refused), RefusalReason::NoBase);
        let refused = building.implement("other", Some(&start), &start).await;
        assert_eq!(reason(refused), RefusalReason::NoSuchChange);

        let schema = building.commits(&[("schema.sql", "1\n")]);
        let api = building.commits(&[("api.rs", "1\n")]);
        let web = building.commits(&[("web.ts", "1\n")]);
        building.implement_first(&schema).await.unwrap();
        let refused = building.implement("api", Some(&start), &api).await;
        assert_eq!(reason(refused), RefusalReason::BaseNotTheHeadBelow);
        building
            .implement("api", Some(&schema), &api)
            .await
            .unwrap();
        building.implement("web", None, &web).await.unwrap();
        let due = |changes: Vec<Option<ImplementedChange>>| {
            let changes = changes.into_iter();
            changes
                .map(|change| change.unwrap().is_due_again)
                .collect::<Vec<_>>()
        };
        assert_eq!(due(building.changes().await), [false, false, false]);

        let sandbox = building.sandbox();
        git(&sandbox, &["checkout", "--quiet", &schema]);
        let schema = building.commits(&[("schema.sql", "2\n")]);
        building.implement_first(&schema).await.unwrap();
        assert_eq!(due(building.changes().await), [false, true, false]);
        let refused = building.implement("api", None, &api).await;
        assert_eq!(reason(refused), RefusalReason::BaseNotAnAncestor);
        git(&sandbox, &["cherry-pick", &api]);
        let api = git(&sandbox, &["rev-parse", "HEAD"]);
        building.implement("api", None, &api).await.unwrap();
        assert_eq!(due(building.changes().await), [false, false, true]);
    }

    #[tokio::test]
    async fn the_commits_named_have_to_be_commits_and_in_order() {
        let building = Building::of(&["schema"]).await;
        let head = building.commits(&[("a", "a\n")]);
        let (start, sandbox) = (building.start.clone(), building.sandbox());
        let tree = git(&sandbox, &["rev-parse", "HEAD^{tree}"]);
        git(&sandbox, &["tag", "--annotate", "v1", "--message", "One"]);
        let tag = git(&sandbox, &["rev-parse", "v1"]);
        let implement = vec![worker::Move::Implement];
        for not_one in [&tree, &tag] {
            let refused = building.implement_first(not_one).await;
            let expected = (RefusalReason::HeadNotACommit, implement.clone());
            assert_eq!(out_of_order(refused), expected);
        }
        git(&sandbox, &["checkout", "--quiet", "--orphan", "unrelated"]);
        let unrelated = building.commits_all();
        for base in [&tree, &tag, &unrelated, &NOWHERE.to_owned()] {
            let refused = building.implement("schema", Some(base), &head).await;
            let expected = (RefusalReason::BaseNotAnAncestor, implement.clone());
            assert_eq!(out_of_order(refused), expected, "{base}");
        }
        let refused = building.implement("schema", Some(&head), &start).await;
        assert_eq!(reason(refused), RefusalReason::BaseNotAnAncestor);
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(building.objects_of_failed_fetches(), 0);
        assert_eq!(building.changes().await, [None]);
        let packs = building.checkout().join(".git/objects/pack");
        assert_eq!(fs::read_dir(packs).unwrap().count(), 0);

        building
            .implement("schema", Some(&start), &start)
            .await
            .unwrap();
        assert_eq!(building.fingerprint().await, "");
    }

    #[tokio::test]
    async fn a_fetch_that_fails_changes_nothing_and_can_be_tried_again() {
        let building = Building::of(&["schema"]).await;
        let head = building.commits(&[("a", "a\n")]);
        let refused = building.implement_first(NOWHERE).await;
        let Err(WorkerCallError::Refused { refusal, .. }) = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(refusal.reason(), RefusalReason::NotFetched);
        let accepted_next: Vec<_> = refusal.accepted_next().collect();
        assert_eq!(accepted_next, [worker::Move::Implement]);
        let checkout = building.checkout();
        let setting = "remote.sandbox-brig-ada.url";
        git(&checkout, &["config", "--unset", setting]);
        let refused = building.implement_first(&head).await;
        assert_eq!(reason(refused), RefusalReason::NotFetched);
        git(&checkout, &["config", setting, "/workspace"]);
        building.sandbox_runs("echo 'not running' >&2; exit 1");
        let refused = building.implement_first(&head).await;
        assert_eq!(reason(refused), RefusalReason::NotFetched);
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(building.objects_of_failed_fetches(), 0);
        let claimed = (TaskState::Claimed, Some(Stage::Implement));
        assert_eq!(
            standing(building.coordinator(), building.task).await,
            claimed
        );
        building.sandbox_runs("shift; exec git upload-pack \"$SANDBOX\"");
        building.implement_first(&head).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_fetch_that_hangs_is_killed_with_all_it_started_after_a_minute() {
        let (time, clock) = Clock::set_at(jiff::Timestamp::UNIX_EPOCH);
        let building = Building::planning(clock, &["schema"]).await;
        let head = building.commits(&[("a", "a\n")]);
        building.sandbox_runs("sleep 1000 & echo $! $$ > \"$HERE/processes\"; wait");
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let made = building.made("schema", Some(&building.start), &head, evidence);
        let coordinator = std::sync::Arc::clone(&building.served.coordinator);
        let (worker, again) = (building.worker, made.clone());
        let call = tokio::spawn(async move { coordinator.implement(worker, made).await });
        let file = building.directory.path().join("processes");
        let processes = || fs::read_to_string(&file).unwrap_or_default();
        until(|| processes().ends_with('\n')).await;
        let second = building.coordinator().implement(worker, again).await;
        assert_eq!(reason(second), RefusalReason::NotFetched);
        time.pass(LONGEST_FETCH.saturating_sub(Duration::from_millis(1)));
        yield_now().await;
        assert!(!call.is_finished());
        time.pass(Duration::from_millis(1));
        assert_eq!(reason(call.await.unwrap()), RefusalReason::NotFetched);
        for process in processes().split_whitespace() {
            until(|| !is_alive(process)).await;
        }
        assert_eq!(building.objects_of_failed_fetches(), 0);
    }

    #[tokio::test]
    async fn a_watched_path_matches_what_is_added_edited_deleted_or_renamed() {
        let building = Building::of(&["schema"]).await;
        let files = [
            ("edited/a.key", "1\n"),
            ("deleted/b.key", "2\n"),
            ("from/c.key", "a long enough text to be found again\n"),
            ("from/d", "another text that is long enough to be found\n"),
            ("untouched/f.key", "6\n"),
        ];
        let base = building.commits(&files);
        let sandbox = building.sandbox();
        fs::create_dir(sandbox.join("to")).unwrap();
        fs::rename(sandbox.join("from/c.key"), sandbox.join("to/c")).unwrap();
        fs::rename(sandbox.join("from/d"), sandbox.join("to/d.key")).unwrap();
        fs::remove_file(sandbox.join("deleted/b.key")).unwrap();
        let head = building.commits(&[("edited/a.key", "one\n"), ("added/e.key", "5\n")]);
        let implemented = building.implement("schema", Some(&base), &head).await;
        let expected = [found(
            "**/*.key",
            &[
                "added/e.key",
                "deleted/b.key",
                "edited/a.key",
                "from/c.key",
                "to/d.key",
            ],
        )];
        assert_eq!(files_of(&implemented.unwrap().watched_paths), expected);
    }

    #[tokio::test]
    async fn a_match_stays_and_an_edited_pattern_counts_from_the_next_move() {
        let building = Building::of(&["schema"]).await;
        let head = building.commits(&[("src/a.rs", "a\n"), (".envrc", "a\n")]);
        let envrc = found(".envrc", &[".envrc"]);
        assert_eq!(building.matched_in(&head).await, slice(&envrc));
        building.add_pattern("src/*").await;
        let off = WatchedPathEdit::SwitchOff(".envrc".into());
        building.watch(off).await;
        let recorded = async || {
            let changes = building.changes().await;
            files_of(&changes[0].as_ref().unwrap().watched_paths)
        };
        assert_eq!(recorded().await, slice(&envrc));

        let head = building.commits(&[("src/b.rs", "b\n")]);
        let own = found("src/*", &["src/a.rs", "src/b.rs"]);
        assert_eq!(building.matched_in(&head).await, slice(&own));
        assert_eq!(recorded().await, [envrc.clone(), own.clone()]);

        let remove = WatchedPathEdit::Remove("src/*".into());
        building.watch(remove).await;
        let head = building.commits(&[("src/c.rs", "c\n")]);
        assert_eq!(building.matched_in(&head).await, []);
        assert_eq!(recorded().await, [envrc, own]);
    }

    #[tokio::test]
    async fn the_files_of_an_earlier_match_stay_when_the_pattern_matches_others() {
        let building = Building::of(&["schema"]).await;
        building.commits(&[("a.key", "a\n")]);
        let sandbox = building.sandbox();
        let first = git(&sandbox, &["rev-parse", "HEAD"]);
        building.implement_first(&first).await.unwrap();
        fs::remove_file(sandbox.join("a.key")).unwrap();
        let second = building.commits(&[("b.key", "b\n")]);
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let made = building.made("schema", Some(&building.start), &second, evidence);
        for _ in 0..2 {
            let coordinator = building.coordinator();
            let implemented = coordinator.implement(building.worker, made.clone()).await;
            let of_this_move = files_of(&implemented.unwrap().watched_paths);
            assert_eq!(of_this_move, [found("**/*.key", &["b.key"])]);
        }
        let changes = building.changes().await;
        let recorded = &changes[0].as_ref().unwrap().watched_paths;
        assert_eq!(files_of(recorded), [found("**/*.key", &["a.key", "b.key"])]);
        assert_eq!(recorded[0].matches, 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_diff_that_takes_too_long_to_read_is_too_large_and_not_tried_again() {
        let (time, clock) = Clock::set_at(jiff::Timestamp::UNIX_EPOCH);
        let building = Building::planning(clock, &["schema"]).await;
        let head = building.commits(&[("a", "a\n")]);
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let made = building.made("schema", Some(&building.start), &head, evidence);
        let info = building.checkout().join(".git/info");
        fs::create_dir_all(&info).unwrap();
        let pipe = info.join("attributes");
        building.sandbox_runs(&format!(
            "git upload-pack \"$SANDBOX\"\nmkfifo '{}'",
            pipe.display()
        ));
        let coordinator = std::sync::Arc::clone(&building.served.coordinator);
        let worker = building.worker;
        let call = tokio::spawn(async move { coordinator.implement(worker, made).await });
        until(|| pipe.exists()).await;
        let read = building.directory.path().join("read");
        let hold = "exec 3> \"$1\"; touch \"$2\"; exec sleep 1000";
        let mut holder = Command::new("sh")
            .args(["-c", hold, "sh"])
            .args([&pipe, &read])
            .spawn()
            .unwrap();
        until(|| read.exists()).await;
        until(|| {
            time.pass(Duration::from_secs(1));
            call.is_finished()
        })
        .await;
        holder.kill().unwrap();
        holder.wait().unwrap();
        assert_eq!(reason(call.await.unwrap()), RefusalReason::ChangeTooLarge);
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(building.objects_of_failed_fetches(), 0);
    }

    fn slice<T: Clone>(one: &T) -> [T; 1] {
        [one.clone()]
    }

    #[tokio::test]
    async fn the_fingerprint_is_that_of_the_diff_with_its_whitespace() {
        let building = Building::of(&["schema"]).await;
        let sandbox = building.sandbox();
        let mut fingerprints = Vec::new();
        let late = |text: &str| "line\n".repeat(2_000) + "run\0" + text + "\n";
        for (base, files) in [
            ("Start\n", [("a", "one\n")]),
            ("Other\n", [("a", "one\n")]),
            ("Start\n", [("a", "one \n")]),
            ("Start\n", [("a", "\0one\n")]),
            ("Start\n", [("a", "\0two\n")]),
            ("Start\n", [("a", &*late("one"))]),
            ("Start\n", [("a", &late("two"))]),
        ] {
            git(&sandbox, &["checkout", "--quiet", &building.start]);
            let base = building.commits(&[("base", base)]);
            let head = building.commits(&files);
            building
                .implement("schema", Some(&base), &head)
                .await
                .unwrap();
            fingerprints.push(building.fingerprint().await);
        }
        assert_eq!(fingerprints[0].len(), 40);
        assert_eq!(fingerprints[0], fingerprints[1]);
        fingerprints.remove(1);
        fingerprints.sort();
        fingerprints.dedup();
        assert_eq!(fingerprints.len(), 6);
    }

    #[tokio::test]
    async fn nothing_in_a_repository_makes_git_run_a_program() {
        let building = Building::of(&["schema"]).await;
        let (checkout, ran) = (building.checkout(), building.directory.path().join("ran"));
        let touch = format!("touch {}", ran.display());
        for hook in ["reference-transaction", "post-checkout", "pre-auto-gc"] {
            let hooks = checkout.join(".git/hooks");
            fs::create_dir_all(&hooks).unwrap();
            let hook = hooks.join(hook);
            fs::write(&hook, format!("#!/bin/sh\n{touch}\n")).unwrap();
            fs::set_permissions(&hook, Permissions::from_mode(0o755)).unwrap();
        }
        for (name, value) in [
            ("diff.shown.textconv", &*touch),
            ("diff.shown.command", &touch),
            ("diff.external", &touch),
            ("filter.shown.smudge", &touch),
            ("core.fsmonitor", &touch),
        ] {
            git(&checkout, &["config", name, value]);
        }
        let of_submodule = format!("160000,{},ext/lib", building.start);
        let sandbox = building.sandbox();
        let add = ["update-index", "--add", "--cacheinfo", &of_submodule];
        git(&sandbox, &add);
        let files = [
            (".gitattributes", "* diff=shown filter=shown\n"),
            ("a", "a\n"),
        ];
        for (name, text) in files {
            fs::write(sandbox.join(name), text).unwrap();
            git(&sandbox, &["add", name]);
        }
        let modules = "[submodule \"lib\"]\n\tpath = ext/lib\n\turl = ../nowhere\n";
        fs::write(sandbox.join(".gitmodules"), modules).unwrap();
        git(&sandbox, &["add", ".gitmodules"]);
        git(&sandbox, &["commit", "--quiet", "--message", "Change"]);
        let head = git(&sandbox, &["rev-parse", "HEAD"]);
        let matched = building.matched_in(&head).await;
        let expected = [
            found(".gitmodules", &[".gitmodules"]),
            found(".gitattributes", &[".gitattributes"]),
        ];
        assert_eq!(matched, expected);
        assert!(!ran.exists());
    }

    impl Building {
        fn ran(&self) -> PathBuf {
            self.directory.path().join("ran")
        }

        fn hook(&self, name: &[u8]) -> Vec<u8> {
            let events = ["reference-transaction", "post-index-change", "pre-auto-gc"];
            let events = events.map(|event| format!("\tevent = {event}\n")).concat();
            let ran = self.ran();
            let command = format!("\tcommand = \"touch '{}'; exit 1\"\n", ran.display());
            let name = [b"[hook \"", name, b"\"]\n"].concat();
            [&name, events.as_bytes(), command.as_bytes()].concat()
        }

        fn held_by_the_checkout(&self) -> String {
            let held = self.commits(&[("a", "a\n")]);
            let fetch = ["fetch", "--quiet", "../sandbox", &held];
            git(&self.checkout(), &fetch);
            held
        }

        fn adds_settings(&self, text: &[u8]) {
            let file = self.checkout().join(".git/config");
            let text = [&fs::read(&file).unwrap(), text].concat();
            fs::write(file, text).unwrap();
        }
    }

    #[tokio::test]
    async fn a_hook_in_the_settings_of_the_checkout_neither_runs_nor_stops_a_move() {
        let building = Building::of(&["schema"]).await;
        let held = building.held_by_the_checkout();
        building.adds_settings(&building.hook(b"one"));
        building.implement_first(&held).await.unwrap();
        let newer = building.commits(&[("b", "b\n")]);
        building.implement_first(&newer).await.unwrap();
        assert_eq!(building.refs().len(), 1);
        cancel(building.coordinator(), building.task).await.unwrap();
        assert_eq!(building.refs(), [""; 0]);
        assert!(!building.ran().exists());
    }

    #[tokio::test]
    async fn a_hook_set_for_all_repositories_does_not_run_in_the_proof() {
        let building = Building::of(&["schema"]).await;
        let settings = env::var_os(SETTINGS_OF_ALL).map(PathBuf::from);
        let Some(settings) = settings.filter(|_| env::var_os(RUNS_AGAIN).is_some()) else {
            let settings = building.directory.path().join("settings");
            let name =
                "implementing::tests::a_hook_set_for_all_repositories_does_not_run_in_the_proof";
            let again = Command::new(env::current_exe().unwrap())
                .args(["--exact", name])
                .env(SETTINGS_OF_ALL, settings)
                .env(RUNS_AGAIN, "")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&again.stdout);
            assert!(
                again.status.success() && said.contains("1 passed"),
                "{said}"
            );
            return;
        };
        let held = building.held_by_the_checkout();
        git(
            &building.checkout(),
            &["checkout", "--quiet", "-b", "other"],
        );
        let included = building.directory.path().join("included");
        fs::write(&included, building.hook(b"only on main")).unwrap();
        let include = format!(
            "[includeIf \"onbranch:main\"]\n\tpath = {}\n",
            included.display()
        );
        fs::write(
            &settings,
            [&building.hook(b"one"), include.as_bytes()].concat(),
        )
        .unwrap();
        building.implement_first(&held).await.unwrap();
        assert!(!building.ran().exists());
    }

    #[tokio::test]
    async fn a_hook_that_is_set_while_a_move_is_fetched_does_not_run() {
        let building = Building::of(&["schema"]).await;
        if git(&building.checkout(), &["version"]).contains(" 2.54.") {
            return;
        }
        let late = building.directory.path().join("late");
        fs::write(&late, building.hook(b"late")).unwrap();
        building.sandbox_runs(
            "cat \"$HERE/late\" >> \"$HERE/checkout/.git/config\"\n\
             exec git upload-pack \"$SANDBOX\"",
        );
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        assert_eq!(building.refs().len(), 1);
        assert!(!building.ran().exists());
    }

    #[tokio::test]
    async fn a_move_is_to_be_tried_again_when_the_hooks_cannot_be_listed() {
        let building = Building::of(&["schema"]).await;
        let file = building.checkout().join(".git/config");
        let before = fs::read(&file).unwrap();
        building.adds_settings(&building.hook(b"first"));
        building.adds_settings("[hook \"long\"]\n\tjobs = 1\n".repeat(80_000).as_bytes());
        let head = building.commits(&[("a", "a\n")]);
        let refused = building.implement_first(&head).await;
        assert_eq!(reason(refused), RefusalReason::NotFetched);
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(building.objects_of_failed_fetches(), 0);
        assert!(!building.ran().exists());
        fs::write(&file, before).unwrap();
        building.implement_first(&head).await.unwrap();
    }

    #[tokio::test]
    async fn what_git_would_not_check_out_safely_is_not_fetched() {
        let building = Building::of(&["schema"]).await;
        let sandbox = building.sandbox();
        let blob = git(&sandbox, &["rev-parse", "HEAD:README.md"]);
        for (entry, name) in [("100644 blob", ".git"), ("100644 blob", "..")] {
            let tree = building.directory.path().join("tree");
            fs::write(&tree, format!("{entry} {blob}\t{name}\n")).unwrap();
            let write = format!("git mktree < '{}'", tree.display());
            let made = Command::new("sh")
                .current_dir(&sandbox)
                .args(["-c", &write])
                .output()
                .unwrap();
            let tree = String::from_utf8(made.stdout).unwrap();
            let commit = ["commit-tree", tree.trim_end(), "-p", "HEAD", "-m", "Bad"];
            let head = git(&sandbox, &commit);
            let refused = building.implement_first(&head).await;
            assert_eq!(reason(refused), RefusalReason::NotFetched, "{name}");
        }
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(building.objects_of_failed_fetches(), 0);
    }

    #[tokio::test]
    async fn a_shallow_clone_does_not_make_the_checkout_shallow() {
        let building = Building::of(&["schema"]).await;
        building.commits(&[("a", "a\n")]);
        let base = building.commits(&[("b", "b\n")]);
        let head = building.commits(&[("c", "c\n")]);
        let sandbox = building.sandbox();
        fs::write(sandbox.join(".git/shallow"), format!("{base}\n")).unwrap();
        let refused = building.implement("schema", Some(&base), &head).await;
        assert_eq!(reason(refused), RefusalReason::NotFetched);
        assert!(!building.checkout().join(".git/shallow").exists());
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(building.objects_of_failed_fetches(), 0);
    }

    #[tokio::test]
    async fn a_file_name_that_is_no_text_is_matched_and_named_in_one_line() {
        let building = Building::of(&["schema"]).await;
        building.add_pattern("odd/**").await;
        let head = building.commits(&[("odd/a\nb", ""), ("odd/--c \"d\"", ""), ("odd/é", "")]);
        let expected = found("odd/**", &["odd/--c \"d\"", r"odd/a\nb", "odd/é"]);
        assert_eq!(building.matched_in(&head).await, [expected]);
    }

    #[tokio::test]
    async fn a_diff_of_too_many_files_is_refused() {
        let building = Building::of(&["schema"]).await;
        let sandbox = building.sandbox();
        let blob = git(&sandbox, &["rev-parse", "HEAD:README.md"]);
        let mut tree = String::new();
        for number in 0..4_096 {
            let name = "n".repeat(120);
            let _ = writeln!(tree, "100644 blob {blob}\t{number:04}{name}");
        }
        let file = building.directory.path().join("tree");
        for depth in 0..2 {
            fs::write(&file, &tree).unwrap();
            let write = format!("git mktree < '{}'", file.display());
            let made = Command::new("sh")
                .current_dir(&sandbox)
                .args(["-c", &write])
                .output()
                .unwrap();
            let id = String::from_utf8(made.stdout).unwrap();
            if depth == 1 {
                let commit = ["commit-tree", id.trim_end(), "-p", "HEAD", "-m", "Big"];
                let head = git(&sandbox, &commit);
                let refused = building.implement_first(&head).await;
                assert_eq!(reason(refused), RefusalReason::ChangeTooLarge);
                break;
            }
            tree.clear();
            for number in 0..4_096 {
                let _ = writeln!(tree, "040000 tree {}\t{number:04}", id.trim_end());
            }
        }
    }

    #[tokio::test]
    async fn the_hidden_refs_go_when_the_task_ends_in_any_way() {
        let building = Building::of(&["schema", "api"]).await;
        let coordinator = building.coordinator();
        let schema = building.commits(&[("a", "a\n")]);
        let api = building.commits(&[("b", "b\n")]);
        let implement_both = async || {
            building.implement_first(&schema).await.unwrap();
            building.implement("api", None, &api).await.unwrap();
            assert_eq!(building.refs().len(), 2);
        };
        let of_another_task = format!("refs/brig/{}1/schema", building.task);
        let checkout = building.checkout();
        let others = [&*of_another_task, "refs/brig/other"];
        for other in others {
            git(&checkout, &["update-ref", other, "HEAD"]);
        }
        let left = building.refs();
        for other in others {
            git(&checkout, &["update-ref", "-d", other]);
        }
        implement_both().await;
        for other in others {
            git(&checkout, &["update-ref", other, "HEAD"]);
        }
        release(coordinator, building.task).await.unwrap();
        assert_eq!(building.refs(), left);
        for other in others {
            git(&checkout, &["update-ref", "-d", other]);
        }
        assert_eq!(building.changes().await, []);

        building.begin(&["schema", "api"]).await;
        implement_both().await;
        cancel(coordinator, building.task).await.unwrap();
        assert_eq!(building.refs(), [""; 0]);
    }

    #[tokio::test]
    async fn the_hidden_refs_go_with_a_worker_that_is_removed() {
        let building = Building::of(&["schema"]).await;
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        let request = RemoveWorkerRequest {
            name: "ada".into(),
            is_forced: true,
            ..Default::default()
        };
        let removal = WorkerRemoval::try_from(request).unwrap();
        let removed = building
            .served
            .coordinator
            .remove_worker(removal, Door::Socket);
        removed.await.unwrap();
        assert_eq!(building.refs(), [""; 0]);
    }

    #[tokio::test]
    async fn hidden_refs_that_could_not_be_deleted_go_when_the_coordinator_starts() {
        let building = Building::of(&["schema"]).await;
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        let (checkout, away) = (building.checkout(), building.directory.path().join("away"));
        fs::rename(&checkout, &away).unwrap();
        cancel(building.coordinator(), building.task).await.unwrap();
        fs::rename(&away, &checkout).unwrap();
        assert_eq!(building.refs().len(), 1);
        let Building {
            served, directory, ..
        } = building;
        let served = served.restart(async || {}).await;
        let checkout = directory.path().join("checkout");
        let refs = || names(&git(&checkout, &["for-each-ref"])).len();
        assert_eq!(refs(), 2);
        served.coordinator.tidy_up_after_the_last_run().await;
        assert_eq!(refs(), 1);
    }

    #[tokio::test]
    async fn only_abandoned_fetches_of_brigs_own_are_deleted_after_a_restart() {
        let building = Building::of(&["schema"]).await;
        let objects = building.checkout().join(".git/objects");
        let made = |name: &str, has_a_lock: bool| {
            let directory = objects.join(name);
            fs::create_dir_all(directory.join("pack")).unwrap();
            fs::write(directory.join("pack/tmp_pack_a"), "a").unwrap();
            has_a_lock.then(|| File::create(directory.join("brig.lock")).unwrap())
        };
        made("tmp_objdir-brig-0123456789abcdef", true);
        let running = made("tmp_objdir-brig-1123456789abcdef", true).unwrap();
        running.lock().unwrap();
        made("tmp_objdir-brig-2123456789abcdef", false);
        made("tmp_objdir-incoming-a", true);
        made("tmp_objdir-brig-mine", true);
        building.coordinator().tidy_up_after_the_last_run().await;
        let entries = fs::read_dir(&objects).unwrap();
        let mut left: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("tmp_"))
            .collect();
        left.sort();
        let expected = [
            "tmp_objdir-brig-1123456789abcdef",
            "tmp_objdir-brig-2123456789abcdef",
            "tmp_objdir-brig-mine",
            "tmp_objdir-incoming-a",
        ];
        assert_eq!(left, expected);
    }

    #[tokio::test]
    async fn a_commit_the_checkout_has_is_accepted_only_from_a_sandbox_that_has_it() {
        let building = Building::of(&["schema"]).await;
        let checkout = building.checkout();
        let tree = format!("{}^{{tree}}", building.start);
        let commit = ["commit-tree", &tree, "-p", &building.start, "-m", "Other"];
        let of_another = git(&checkout, &commit);
        let hidden = format!("refs/brig/{}1/schema", building.task);
        git(&checkout, &["update-ref", &hidden, &of_another]);
        let refused = building.implement_first(&of_another).await;
        assert_eq!(reason(refused), RefusalReason::NotFetched);
        assert_eq!(building.refs().len(), 1);

        let sandbox = building.sandbox();
        let from = checkout.to_str().unwrap();
        git(&sandbox, &["fetch", "--quiet", from, &of_another]);
        building.implement_first(&of_another).await.unwrap();
        assert_eq!(building.refs().len(), 2);
        assert_eq!(building.objects_of_failed_fetches(), 0);
        assert!(!checkout.join(".git/shallow").exists());
    }

    #[tokio::test]
    async fn the_sandbox_is_not_told_the_commits_of_other_tasks() {
        let building = Building::of(&["schema"]).await;
        let checkout = building.checkout();
        let tree = format!("{}^{{tree}}", building.start);
        let commit = ["commit-tree", &tree, "-p", &building.start, "-m", "Other"];
        let of_another = git(&checkout, &commit);
        git(&checkout, &["update-ref", "refs/brig/99/a", &of_another]);
        building.sandbox_runs("tee \"$HERE/heard\" | git upload-pack \"$SANDBOX\"");
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        let request = fs::read(building.directory.path().join("heard")).unwrap();
        let request = String::from_utf8_lossy(&request);
        assert!(request.contains(&format!("have {}", building.start)));
        assert!(!request.contains(&of_another));
    }

    #[tokio::test]
    async fn what_one_claim_can_leave_in_the_checkout_is_limited() {
        let building = Building::of(&["schema"]).await;
        let pool = building.coordinator().store.pool();
        let fetched = async || {
            let sql = "SELECT fetched_bytes FROM claims";
            let bytes = sqlx::query_scalar::<_, i64>(sql).fetch_one(pool).await;
            u64::try_from(bytes.unwrap()).unwrap()
        };
        let packs = building.checkout().join(".git/objects/pack");
        let kept = || {
            let packs = fs::read_dir(&packs).unwrap();
            packs
                .map(|pack| pack.unwrap().metadata().unwrap().len())
                .sum::<u64>()
        };
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        assert!(fetched().await > 0);
        assert_eq!(fetched().await, kept());
        let head = building.commits(&[("b", "b\n")]);
        building.implement_first(&head).await.unwrap();
        assert_eq!(fetched().await, kept());

        let room = 64 * 1024;
        let left = i64::try_from(MOST_FETCHED_FOR_A_CLAIM - room).unwrap();
        let update = sqlx::query("UPDATE claims SET fetched_bytes = ?1").bind(left);
        update.execute(pool).await.unwrap();
        let before = kept();
        let mut random = vec![0; 256 * 1024];
        getrandom::fill(&mut random).unwrap();
        for (name, bytes) in [("big", &random[..]), ("just", &random[..64_900])] {
            git(&building.sandbox(), &["checkout", "--quiet", &head]);
            fs::write(building.sandbox().join(name), bytes).unwrap();
            let refused = building.implement_first(&building.commits_all()).await;
            assert_eq!(reason(refused), RefusalReason::TooManyBytes, "{name}");
        }
        assert_eq!(kept(), before);
        assert_eq!(building.objects_of_failed_fetches(), 0);
        building.implement_first(&head).await.unwrap();
    }

    #[tokio::test]
    async fn git_that_is_stopped_removes_its_own_locks_and_no_others() {
        let building = Building::of(&["schema"]).await;
        let (checkout, clock) = (building.checkout(), Clock::system());
        let git_directory = checkout.join(".git");
        let head = building.start.parse::<CommitId>().unwrap();
        let task = TaskId(building.task);
        git(&checkout, &["pack-refs", "--all"]);
        let of_the_operator = git_directory.join("refs/heads/main.lock");
        fs::write(&of_the_operator, "").unwrap();
        let hook = git_directory.join("hooks/reference-transaction");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        let begun = building.directory.path().join("begun");
        let script = format!(
            "#!/bin/sh\ntest $1 = prepared || exit 0\ntouch '{}'\nexec sleep 1000\n",
            begun.display()
        );
        write_program(&hook, &script);

        let mut update = Command::new("git");
        update
            .current_dir(&checkout)
            .args(["update-ref", "refs/brig/1/schema", head.as_str()]);
        let lock = git_directory.join("refs/brig/1/schema.lock");
        let running = crate::git::finish(update, &b""[..], 1_024);
        {
            let mut running = std::pin::pin!(running);
            let is_locked = until(|| begun.exists() && lock.exists());
            tokio::select! {
                _ = &mut running => panic!("the hook did not hold it"),
                () = is_locked => {}
            }
        }
        assert!(!lock.exists());
        assert!(of_the_operator.exists());
        fs::remove_file(&hook).unwrap();
        let checkout = RegisteredCheckout::at(&clock, &checkout);
        checkout.keep(task, "schema", &head).await.unwrap();
        checkout.forget(task, &BTreeSet::new()).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_task_released_during_the_fetch_keeps_no_ref() {
        let building = Building::of(&["schema"]).await;
        let head = building.commits(&[("a", "a\n")]);
        building.sandbox_runs(
            "touch \"$HERE/begun\"\n\
             until test -e \"$HERE/go\"; do sleep 0.01; done\n\
             exec git upload-pack \"$SANDBOX\"",
        );
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let made = building.made("schema", Some(&building.start), &head, evidence);
        let coordinator = std::sync::Arc::clone(&building.served.coordinator);
        let worker = building.worker;
        let call = tokio::spawn(async move { coordinator.implement(worker, made).await });
        let here = building.directory.path();
        until(|| here.join("begun").exists()).await;
        release(building.coordinator(), building.task)
            .await
            .unwrap();
        fs::write(here.join("go"), "").unwrap();
        let ended = call.await.unwrap();
        assert!(matches!(ended, Err(WorkerCallError::NoLongerHeld(_))));
        assert_eq!(building.refs(), [""; 0]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_verdict_to_open_accepted_during_the_fetch_covers_only_what_it_judged() {
        let building = Building::of(&["schema"]).await;
        let first = building.commits(&[("a", "a\n")]);
        building.implement_first(&first).await.unwrap();
        let checked = building.check("schema", &first, worker::ChecksResult::Pass);
        checked.await.unwrap();
        building.review("schema", &[PASS]).await.unwrap();
        let second = building.commits(&[("a", "b\n")]);
        building.sandbox_runs(
            "touch \"$HERE/begun\"\n\
             until test -e \"$HERE/go\"; do sleep 0.01; done\n\
             exec git upload-pack \"$SANDBOX\"",
        );
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let made = building.made("schema", Some(&building.start), &second, evidence);
        let coordinator = std::sync::Arc::clone(&building.served.coordinator);
        let worker = building.worker;
        let call = tokio::spawn(async move { coordinator.implement(worker, made).await });
        let here = building.directory.path();
        until(|| here.join("begun").exists()).await;
        let request = worker::VerdictRequest {
            task_id: building.task,
            recommendation: worker::Recommendation::Open.into(),
            changes: vec![worker::ChangeInVerdict {
                change: "schema".into(),
                commit: Some(first.clone()),
                ..Default::default()
            }],
            reasons_attachment_id: building.attach(AttachmentLabel::VerdictReasons).await,
        };
        let verdict = request.try_into().unwrap();
        let accepted = building.coordinator().make_move(worker, verdict).await;
        accepted.unwrap();
        let shown = async || {
            let task = building.coordinator().task(TaskId(building.task)).await;
            let task = task.unwrap();
            let stage = task.summary.claim.unwrap().progress.stage;
            (stage, task.verdict.unwrap(), task.changes)
        };
        let before = shown().await;
        assert_eq!(before.0, Some(Stage::Open));
        fs::write(here.join("go"), "").unwrap();
        let refused = call.await.unwrap();
        assert_eq!(reason(refused), RefusalReason::VerdictAccepted);
        assert_eq!(shown().await, before);
        let coordinator = building.coordinator();
        let declared = declare(coordinator, worker, building.task, "schema", |_| ());
        let refused = declared.await;
        assert_eq!(reason(refused), RefusalReason::VerdictAccepted);
        assert_eq!(shown().await, before);
        let changes = building.changes().await;
        assert_eq!(changes[0].as_ref().unwrap().head, first);
        let hidden = format!("refs/brig/{}/schema {first}", building.task);
        assert_eq!(building.refs(), [hidden]);
    }

    #[tokio::test]
    async fn an_implement_move_is_refused_where_the_stage_does_not_accept_it() {
        let building = Building::of(&["schema"]).await;
        let coordinator = building.coordinator();
        let head = building.commits(&[("a", "a\n")]);
        let plan = building.attach(AttachmentLabel::Plan).await;
        let made = building.made("schema", Some(&building.start), &head, plan);
        let refused = coordinator.implement(building.worker, made).await;
        assert_eq!(reason(refused), RefusalReason::AttachmentLabel);
        cancel(coordinator, building.task).await.unwrap();
        let report = add_in(coordinator, "brig", TaskKind::Report, Priority::Normal).await;
        let handed = next(coordinator, building.worker).await;
        assert_eq!(handed, Some((report, true)));
        let confirmed = coordinator.confirm_start(building.worker, TaskId(report));
        confirmed.await.unwrap();
        let evidence = AttachmentLabel::Evidence;
        let evidence = attach(coordinator, building.worker, report, evidence, "- So");
        let request = ImplementRequest {
            task_id: report,
            change: "schema".into(),
            base: Some(building.start.clone()),
            head,
            evidence_attachment_id: evidence.await.unwrap(),
        };
        let refused = coordinator.implement(building.worker, request.try_into().unwrap());
        let expected = (
            RefusalReason::MoveOutOfOrder,
            vec![worker::Move::from(Move::Plan)],
        );
        assert_eq!(out_of_order(refused.await.map(drop)), expected);
        hand_in_a_report(coordinator, building.worker, report).await;
    }
}
