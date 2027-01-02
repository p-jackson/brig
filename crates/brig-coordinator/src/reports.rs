use brig_domain::NewMove;
use brig_proto::worker::{Refusal, RefusalReason};

use crate::claims::WorkerCallError;
use crate::git::{FetchError, OF_A_REPORT, RegisteredCheckout};
use crate::implementing::{not_fetched, reason_for, refused};
use crate::moves::Accepted;
use crate::store::BegunReport;
use crate::to_its_end::ToItsEnd;

impl ToItsEnd {
    pub async fn fetch_and_hand_in(
        &self,
        worker: i64,
        made: &NewMove,
    ) -> Result<Accepted, WorkerCallError> {
        let task = made.task;
        let earlier = self.fetches.what_is_fetched_is_done_with(worker);
        if self.while_awaited(earlier).await.is_none() {
            return Err(RefusalReason::NotFetched.into());
        }
        let begun = self.store.begin_report(worker, made, self.clock.now());
        let (source, accepted_next) = match begun.await? {
            BegunReport::Accepted => return Ok(Accepted::default()),
            BegunReport::ToFetch {
                source,
                accepted_next,
            } => (source, accepted_next),
        };
        let commit = made.commit_to_keep();
        let commit = commit.ok_or(RefusalReason::CoordinatorFailed)?;
        let Some(alone) = self.fetches.begin(worker) else {
            return Err(refused(task, RefusalReason::NotFetched, &accepted_next));
        };
        let checkout = RegisteredCheckout::at(&self.clock, &source.checkout);
        let fetched = checkout.fetch_alone(&source.worker_name, task, commit, source.room);
        let Some(fetched) = self.while_awaited(fetched).await else {
            return Err(refused(task, RefusalReason::NotFetched, &accepted_next));
        };
        let fetched = fetched.map_err(|error| {
            let refusal = Refusal::from(reason_for(task, &error));
            let refusal = match error {
                FetchError::HeadNotACommit => refusal.naming("commit"),
                _ => refusal,
            };
            let refusal = refusal.accepting(accepted_next.iter().copied());
            WorkerCallError::from(refusal).about(task)
        })?;
        alone.is_fetched();
        self.store
            .count_fetched(source.claim, fetched.bytes)
            .await?;
        let packs = fetched.let_out().map_err(|error| {
            let reason = not_fetched(task, &error);
            refused(task, reason, &accepted_next)
        })?;
        self.store.record_packs(source.claim, &packs).await?;
        let keep = checkout.keep(task, OF_A_REPORT, commit);
        let store = &self.store;
        Box::pin(store.make_move_and(worker, made, self.clock.now(), keep)).await
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::Arc;

    use brig_domain::{
        AttachmentLabel, HistoryFilter, MoveValues, ReportedWork, TaskId, TaskState,
    };
    use brig_proto::host::{Priority, TaskKind};
    use brig_proto::worker::{self, ReportRequest};

    use super::*;
    use crate::claims::tests::{add_in, live_in, out_of_order, reason, release, start};
    use crate::git::MOST_FETCHED_FOR_A_CLAIM;
    use crate::implementing::tests::{Building, git, until};
    use crate::packs::tests::Left;
    use crate::{
        Change, Clock, DeleteLeftoverError, DeletedLeftover, Door, Edit, HostSideChange, Leftover,
        OpenReviewError, RemainingRef, Update,
    };

    impl Building {
        async fn hands_in(&self, commit: &str) -> Result<Accepted, WorkerCallError> {
            let made = self.report(Some(commit), Some("try/cache")).await;
            self.coordinator().make_move(self.worker, made).await
        }

        pub async fn report(&self, commit: Option<&str>, branch: Option<&str>) -> NewMove {
            let request = ReportRequest {
                task_id: self.task,
                report_attachment_id: self.attach(AttachmentLabel::Report).await,
                commit: commit.map(Into::into),
                branch: branch.map(Into::into),
            };
            request.try_into().unwrap()
        }

        fn kept(&self, commit: &str) -> String {
            format!("refs/brig/{}/report {commit}", self.task)
        }

        async fn all_leftovers(&self) -> Vec<Leftover> {
            self.coordinator().leftovers().await.unwrap()
        }

        async fn lays_out(&self) -> Result<PathBuf, OpenReviewError> {
            let coordinator = &self.served.coordinator;
            let review = coordinator.open_review(TaskId(self.task)).await?;
            assert_eq!(review.changes, []);
            assert_eq!(review.edit, None);
            assert_eq!(
                git(&review.path, &["rev-parse", "HEAD"]),
                review.commit.as_str()
            );
            Ok(review.path)
        }

        async fn deletes_leftover(&self, id: i64) -> Result<DeletedLeftover, DeleteLeftoverError> {
            let coordinator = &self.served.coordinator;
            coordinator.delete_leftover(id, Door::Socket).await
        }

        async fn state(&self) -> TaskState {
            let task = self.coordinator().task(TaskId(self.task)).await;
            task.unwrap().summary.state
        }

        async fn starts_again(self) -> Self {
            let served = self.served.restart(async || {}).await;
            served.coordinator.tidy_up_after_the_last_run().await;
            Self { served, ..self }
        }
    }

    #[tokio::test]
    async fn the_pack_of_a_kept_commit_goes_after_its_leftover_is_deleted() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        building.hands_in(&commit).await.unwrap();
        assert_eq!(building.state().await, TaskState::Complete);
        let path = building.lays_out().await.unwrap();
        let (hands, _) = Clock::set_at(Clock::system().now());
        let left = Left::new(building, commit, hands);
        left.has_sandboxes(false).await;
        assert!(!left.would_go().await);
        let [leftover] = &left.building.all_leftovers().await[..] else {
            panic!("there is not one Leftover");
        };
        fs::write(path.join("mine"), "mine\n").unwrap();
        left.building.deletes_leftover(leftover.id).await.unwrap();
        assert!(!left.would_go().await);
        let [worktree] = &left.building.all_leftovers().await[..] else {
            panic!("the edited worktree is not a Leftover");
        };
        left.building.deletes_leftover(worktree.id).await.unwrap();
        assert!(left.would_go().await);
    }

    #[tokio::test]
    async fn the_commit_of_a_report_is_kept_until_the_host_side_deletes_it() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        let made = building.report(Some(&commit), Some("try/cache")).await;
        for _ in 0..2 {
            let made = made.clone();
            let accepted = building.coordinator().make_move(building.worker, made);
            assert_eq!(accepted.await.unwrap(), Accepted::default());
        }
        assert_eq!(building.state().await, TaskState::Complete);
        assert_eq!(building.refs(), [building.kept(&commit)]);
        assert_eq!(building.objects_of_failed_fetches(), 0);
        let bare = NewMove {
            values: MoveValues::Report(ReportedWork::default()),
            ..made
        };
        let refused = building.coordinator().make_move(building.worker, bare);
        assert_eq!(reason(refused.await), RefusalReason::NoTaskHeld);

        let building = building.starts_again().await;
        assert_eq!(building.refs(), [building.kept(&commit)]);
        let task = building.coordinator().task(TaskId(building.task)).await;
        let report = task.unwrap().report.unwrap();
        assert_eq!(report.attachment.worker.as_deref(), Some("ada"));
        assert_eq!(report.commit.as_deref(), Some(&*commit));
        assert_eq!(report.branch.as_deref(), Some("try/cache"));
        let kept = building.all_leftovers().await;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].task, TaskId(building.task));
        assert_eq!(kept[0].path, building.checkout());
        assert_eq!(kept[0].commit.as_ref().unwrap().as_str(), commit);

        let path = building.lays_out().await.unwrap();
        building.coordinator().tidy_up_worktrees(None).await;
        assert_eq!(building.lays_out().await.unwrap(), path);
        assert_eq!(fs::read_to_string(path.join("a")).unwrap(), "1\n");
        let building = building.starts_again().await;
        assert!(path.exists());
        assert_eq!(building.all_leftovers().await, kept);

        let mut updates = building.coordinator().updates();
        building.deletes_leftover(kept[0].id).await.unwrap();
        let changed = Update::Task(TaskId(building.task));
        assert_eq!(updates.next().await, Some(changed));
        assert!(!path.exists());
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(building.all_leftovers().await, []);
        let refused = building.lays_out().await;
        assert!(matches!(refused, Err(OpenReviewError::TaskEnded { .. })));
        let refused = building.deletes_leftover(kept[0].id).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Unknown(_))));
    }

    #[tokio::test]
    async fn what_the_operator_did_with_the_commit_outlives_it() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        building.hands_in(&commit).await.unwrap();
        let path = building.lays_out().await.unwrap();
        fs::write(path.join("a"), "mine\n").unwrap();
        building.coordinator().tidy_up_worktrees(None).await;
        let kept = building.all_leftovers().await;
        assert_eq!(kept.len(), 1);
        let deleted = building.deletes_leftover(kept[0].id).await.unwrap();
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(fs::read_to_string(path.join("a")).unwrap(), "mine\n");
        let left = building.all_leftovers().await;
        assert_eq!(deleted.worktree.as_ref(), left.first());
        assert_eq!(deleted.remaining_ref, None);
        assert_eq!((left.len(), &left[0].path), (1, &path));
        assert_eq!(left[0].commit, None);
        building.deletes_leftover(left[0].id).await.unwrap();
        assert!(!path.exists());
        assert_eq!(building.all_leftovers().await, []);
    }

    #[tokio::test]
    async fn an_edited_worktree_of_the_commit_is_left_alone() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        building.hands_in(&commit).await.unwrap();
        let path = building.lays_out().await.unwrap();
        fs::write(path.join("a"), "mine\n").unwrap();
        let coordinator = &building.served.coordinator;
        let review = coordinator.open_review(TaskId(building.task)).await;
        let review = review.unwrap();
        assert_eq!(review.edit, Some(Edit::File("a".into())));
        assert_eq!(review.commit.as_str(), commit);
    }

    #[tokio::test]
    async fn a_commit_git_cannot_let_go_of_stays_a_leftover() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        building.hands_in(&commit).await.unwrap();
        let kept = building.all_leftovers().await;
        let directory = format!(".git/refs/brig/{}", building.task);
        let lock = building.checkout().join(directory).join("report.lock");
        fs::write(&lock, "").unwrap();
        let refused = building.deletes_leftover(kept[0].id).await.unwrap_err();
        let expected = format!(
            "could not delete the commit {commit} from {}, so it is still a Leftover",
            building.checkout().display()
        );
        assert_eq!(refused.to_string(), expected);
        assert_eq!(building.all_leftovers().await, kept);
        assert_eq!(building.refs(), [building.kept(&commit)]);
        let deletions = async || {
            let every = HistoryFilter::default();
            let changes = building.coordinator().history(&every).await;
            let changes = changes.unwrap().into_iter();
            let deleted =
                |change: &HostSideChange| matches!(change.change, Change::LeftoverDeleted { .. });
            changes.filter(deleted).count()
        };
        assert_eq!(deletions().await, 0);
        fs::remove_file(&lock).unwrap();
        building.deletes_leftover(kept[0].id).await.unwrap();
        assert_eq!(deletions().await, 1);
        assert_eq!(building.refs(), [""; 0]);
    }

    #[tokio::test]
    async fn the_ref_in_a_checkout_that_is_missing_is_deleted_once_it_is_back() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        building.hands_in(&commit).await.unwrap();
        let path = building.lays_out().await.unwrap();
        let away = building.directory.path().join("away");
        fs::rename(building.checkout(), &away).unwrap();
        let kept = building.all_leftovers().await;
        let refused = building.lays_out().await.unwrap_err();
        let expected = format!(
            "the commit of Task {} is kept in the checkout {}, which is missing: put it back, or \
             `brig leftover delete {}` if you do not want the commit",
            building.task,
            building.checkout().display(),
            kept[0].id
        );
        assert_eq!(refused.to_string(), expected);
        let deleted = building.deletes_leftover(kept[0].id).await.unwrap();
        let remaining = RemainingRef {
            name: format!("refs/brig/{}/report", building.task),
            checkout: building.checkout(),
        };
        assert_eq!(deleted.remaining_ref, Some(remaining));
        let left = building.all_leftovers().await;
        assert_eq!(deleted.worktree.as_ref(), left.first());
        assert_eq!((left.len(), &left[0].path), (1, &path));

        fs::create_dir(building.checkout()).unwrap();
        git(building.directory.path(), &["init", "--quiet"]);
        let building = building.starts_again().await;
        fs::remove_dir(building.checkout()).unwrap();
        fs::rename(&away, building.checkout()).unwrap();
        assert_eq!(building.refs(), [building.kept(&commit)]);
        let building = building.starts_again().await;
        assert_eq!(building.refs(), [""; 0]);
    }

    #[tokio::test]
    async fn the_commit_outlives_the_tidy_up_of_a_claim_that_knew_the_checkout_by_another_path() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        building.hands_in(&commit).await.unwrap();
        let alias = building.directory.path().join("alias");
        symlink(building.checkout(), &alias).unwrap();
        let pool = building.coordinator().store.pool();
        let grace = live_in(&building.served.coordinator, "grace", "brig").await;
        sqlx::query("UPDATE workers SET checkout = ?1 WHERE id = ?2")
            .bind(alias.to_str().unwrap())
            .bind(grace)
            .execute(pool)
            .await
            .unwrap();
        let earlier = "INSERT INTO claims (task_id, worker_id, claimed_at_ms, ended_at_ms,
                           has_fetched, brig_worker_version, kit_hash)
                       VALUES (?1, ?2, 1, 2, 1, '1', '1')";
        let earlier = sqlx::query(earlier).bind(building.task).bind(grace);
        earlier.execute(pool).await.unwrap();
        let building = building.starts_again().await;
        assert_eq!(building.refs(), [building.kept(&commit)]);
        let kept = building.all_leftovers().await;
        building.deletes_leftover(kept[0].id).await.unwrap();
        assert_eq!(building.refs(), [""; 0]);
    }

    #[tokio::test]
    async fn a_report_whose_commit_is_not_fetched_can_be_handed_in_again() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        building.sandbox_runs("exit 1");
        let made = building.report(Some(&commit), None).await;
        let hand_in = async |made: &NewMove| {
            let made = made.clone();
            let handed_in = building.coordinator().make_move(building.worker, made);
            handed_in.await
        };
        assert_eq!(reason(hand_in(&made).await), RefusalReason::NotFetched);
        assert_eq!(building.state().await, TaskState::Claimed);
        assert_eq!(building.all_leftovers().await, []);
        building.sandbox_runs("shift; exec git upload-pack \"$SANDBOX\"");

        let sandbox = building.sandbox();
        git(&sandbox, &["tag", "--annotate", "v1", "--message", "One"]);
        for other in ["v1", "HEAD^{tree}"] {
            let other = git(&sandbox, &["rev-parse", other]);
            let refused = building.hands_in(&other).await;
            let not_a_commit = RefusalReason::HeadNotACommit;
            let expected = (not_a_commit, vec![worker::Move::Report]);
            assert_eq!(out_of_order(refused), expected);
        }
        let nowhere = "0123456789".repeat(4);
        let refused = building.hands_in(&nowhere).await;
        assert_eq!(reason(refused), RefusalReason::NotFetched);
        let pool = building.coordinator().store.pool();
        let use_up = async |bytes: u64| {
            let bytes = i64::try_from(bytes).unwrap();
            let update = sqlx::query("UPDATE claims SET fetched_bytes = ?1").bind(bytes);
            update.execute(pool).await.unwrap();
        };
        use_up(MOST_FETCHED_FOR_A_CLAIM).await;
        assert_eq!(reason(hand_in(&made).await), RefusalReason::TooManyBytes);
        use_up(0).await;
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(building.objects_of_failed_fetches(), 0);
        hand_in(&made).await.unwrap();
        assert_eq!(building.refs(), [building.kept(&commit)]);
    }

    #[tokio::test]
    async fn a_ref_of_a_report_that_was_never_accepted_goes_with_the_claim() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        let stop = "CREATE TRIGGER stop BEFORE UPDATE OF completed_at_ms ON tasks
                    BEGIN SELECT RAISE(FAIL, 'stopped'); END";
        let pool = building.coordinator().store.pool();
        sqlx::query(stop).execute(pool).await.unwrap();
        building.hands_in(&commit).await.unwrap_err();
        assert_eq!(building.refs(), [""; 0]);
        let update = [
            "update-ref",
            &*format!("refs/brig/{}/report", building.task),
        ];
        git(&building.checkout(), &[&update[..], &["HEAD"]].concat());
        release(building.coordinator(), building.task)
            .await
            .unwrap();
        assert_eq!(building.refs(), [""; 0]);
        sqlx::query("DROP TRIGGER stop")
            .execute(pool)
            .await
            .unwrap();

        assert_eq!(
            start(building.coordinator(), building.worker).await,
            building.task
        );
        building.plans(&[]).await;
        building.hands_in(&commit).await.unwrap();
        let forget_it_was_tidied = "UPDATE claims SET tidied_at_ms = NULL";
        sqlx::query(forget_it_was_tidied)
            .execute(pool)
            .await
            .unwrap();
        let building = building.starts_again().await;
        assert_eq!(building.refs(), [building.kept(&commit)]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_task_released_while_its_commit_is_fetched_keeps_nothing() {
        let building = Building::a_report().await;
        let commit = building.commits(&[("a", "1\n")]);
        building.sandbox_runs(
            "touch \"$HERE/begun\"\n\
             until test -e \"$HERE/go\"; do sleep 0.01; done\n\
             exec git upload-pack \"$SANDBOX\"",
        );
        let made = building.report(Some(&commit), None).await;
        let coordinator = Arc::clone(&building.served.coordinator);
        let (worker, again) = (building.worker, made.clone());
        let call = tokio::spawn(async move { coordinator.make_move(worker, made).await });
        let here = building.directory.path();
        until(|| here.join("begun").exists()).await;
        let second = building.coordinator().make_move(worker, again).await;
        assert_eq!(reason(second), RefusalReason::NotFetched);
        release(building.coordinator(), building.task)
            .await
            .unwrap();
        fs::write(here.join("go"), "").unwrap();
        let ended = call.await.unwrap();
        assert!(matches!(ended, Err(WorkerCallError::NoLongerHeld(_))));
        assert_eq!(building.refs(), [""; 0]);
        assert_eq!(building.all_leftovers().await, []);
    }

    #[tokio::test]
    async fn the_worker_of_a_dependent_task_is_handed_the_commit_and_the_branch() {
        let building = Building::a_report().await;
        let coordinator = building.coordinator();
        let grace = live_in(&building.served.coordinator, "grace", "brig").await;
        let then = add_in(coordinator, "brig", TaskKind::Report, Priority::Normal).await;
        let depend = "INSERT INTO task_dependencies (task_id, dependency_id) VALUES (?1, ?2)";
        let depend = sqlx::query(depend).bind(then).bind(building.task);
        depend.execute(coordinator.store.pool()).await.unwrap();
        let other = add_in(coordinator, "brig", TaskKind::Report, Priority::Normal).await;
        assert_eq!(start(coordinator, grace).await, other);
        let commit = building.commits(&[("a", "1\n")]);
        building.hands_in(&commit).await.unwrap();

        let next = coordinator.next_task(building.worker).await.unwrap();
        let next = next.unwrap().task;
        assert_eq!(next.summary.id.0, then);
        let report = next.dependencies[0].report.as_ref().unwrap();
        assert_eq!(report.commit.as_deref(), Some(&*commit));
        assert_eq!(report.branch.as_deref(), Some("try/cache"));
        let task = TaskId(building.task);
        let read = async |worker| {
            let read = coordinator.task_in_held_project(worker, task).await;
            read.unwrap().0.report
        };
        assert_eq!(read(building.worker).await.as_ref(), Some(report));
        assert_eq!(read(grace).await, None);
    }
}
