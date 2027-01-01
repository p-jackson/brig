use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use brig_domain::HistoryFilter;
use jiff::Timestamp;
use sqlx::query;
use sqlx::sqlite::{SqliteConnection, SqliteTransaction};
use sqlx::types::Json;
use tokio::sync::OwnedMutexGuard;

use super::Store;
use super::tasks::has_task;
use crate::{Change, Door, HostSideChange, ReadError, Unknown};

pub struct Writing {
    transaction: SqliteTransaction<'static>,
    _turn: OwnedMutexGuard<()>,
}

impl Writing {
    pub async fn commit(self) -> Result<(), sqlx::Error> {
        self.transaction.commit().await
    }
}

impl Deref for Writing {
    type Target = SqliteConnection;

    fn deref(&self) -> &SqliteConnection {
        &self.transaction
    }
}

impl DerefMut for Writing {
    fn deref_mut(&mut self) -> &mut SqliteConnection {
        &mut self.transaction
    }
}

impl Store {
    pub(super) async fn begin_change(&self) -> Result<Writing, sqlx::Error> {
        let turn = Arc::clone(&self.turn_to_write).lock_owned().await;
        Ok(Writing {
            transaction: self.pool.begin_with("BEGIN IMMEDIATE").await?,
            _turn: turn,
        })
    }

    pub async fn history(&self, filter: &HistoryFilter) -> Result<Vec<HostSideChange>, ReadError> {
        if let Some(id) = filter.task
            && !has_task(&self.pool, id).await?
        {
            return Err(Unknown::Task(id).into());
        }
        let task = filter.task.map(|id| id.0);
        let since = filter.since.map(Timestamp::as_millisecond);
        let changes = query!(
            r#"SELECT at_ms, door AS "door: Door", change AS "change: Json<Change>",
                 (SELECT dropped_at_ms FROM dropped_approvals
                  WHERE change ->> 'kind' = 'task_approved'
                      AND verdict_id = change ->> 'verdict_id') AS "dropped_at_ms: i64"
             FROM host_side_changes
             WHERE (?1 IS NULL OR at_ms >= ?1) AND (?2 IS NULL OR task_id = ?2) ORDER BY id"#,
            since,
            task
        )
        .try_map(|row| {
            Ok(HostSideChange {
                at: time_of(row.at_ms)?,
                door: row.door,
                change: row.change.0,
                dropped_at: row.dropped_at_ms.map(time_of).transpose()?,
            })
        })
        .fetch_all(&self.pool)
        .await?;
        Ok(changes)
    }
}

pub fn time_of(at_ms: i64) -> Result<Timestamp, sqlx::Error> {
    Timestamp::from_millisecond(at_ms).map_err(|error| sqlx::Error::Decode(error.into()))
}

pub async fn record_change(
    connection: &mut SqliteConnection,
    at: Timestamp,
    door: Door,
    change: Change,
) -> Result<(), sqlx::Error> {
    let at = at.as_millisecond();
    let task = change.task_id();
    let change = Json(change);
    query!(
        "INSERT INTO host_side_changes (at_ms, door, change, task_id) VALUES (?1, ?2, ?3, ?4)",
        at,
        door,
        change,
        task
    )
    .execute(connection)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::pin::pin;
    use std::task::{Context, Waker};

    use brig_domain::{ChangeInVerdict, CoveredCommits, Priority, RiskLevel};

    use super::*;
    use crate::claims::tests::served;
    use crate::{Clock, Edited, EditedRepository, EditedTask, Paths};

    const ONE_OF_EACH_KIND: &str = r#"INSERT INTO host_side_changes (at_ms, door, change) VALUES
             (1, 'socket', '{"kind":"project_created","name":"web"}'),
             (2, 'board', '{"kind":"project_renamed","old_name":"web","new_name":"site"}'),
             (3, 'socket', '{"kind":"task_added","task_id":1,"project":"site","title":"Look"}'),
             (4, 'socket', '{"kind":"task_released","task_id":1,"worker":"ada","reason":null}'),
             (5, 'board', '{"kind":"task_cancelled","task_id":1,"worker":null,"reason":"No"}'),
             (6, 'socket', '{"kind":"repository_added","name":"brig","path":"/srv/brig"}'),
             (7, 'socket', '{"kind":"worker_registered","name":"ada"}'),
             (8, 'socket', '{"kind":"worker_confirmed","name":"ada"}'),
             (9, 'socket', '{"kind":"worker_removed","name":"ada"}'),
             (10, 'board', '{"kind":"task_edited","task_id":1,
                 "title":{"before":"Look","after":"Look again"},
                 "description":{"before":null,"after":"Why?"},
                 "ticket":{"before":"ENG-1","after":null},
                 "is_part_of_ticket":{"before":true,"after":false},
                 "minimum_risk":{"before":"medium","after":null},
                 "priority":{"before":"normal","after":"high"},
                 "depends_on":{"before":[2,3],"after":[]}}'),
             (11, 'socket', '{"kind":"task_edited","task_id":1}'),
             (12, 'socket',
              '{"kind":"follow_up_marked","follow_up_id":2,"task_id":1,"became_task_id":3}'),
             (13, 'board', '{"kind":"follow_up_unmarked","follow_up_id":2,"task_id":1}'),
             (14, 'socket', '{"kind":"guidance_added","task_id":1,"attachment_id":2}'),
             (15, 'socket', '{"kind":"watched_path_added","repository":"brig",
                 "pattern":"docs/**","label":"Rules"}'),
             (16, 'socket', '{"kind":"watched_path_removed","repository":"brig",
                 "pattern":"docs/**","label":"Rules"}'),
             (17, 'socket', '{"kind":"default_watched_path_switched_off","repository":"brig",
                 "pattern":"Procfile"}'),
             (18, 'socket', '{"kind":"default_watched_path_switched_on","repository":"brig",
                 "pattern":"Procfile"}'),
             (19, 'socket', '{"kind":"repository_edited","name":"brig",
                 "path":{"before":"/srv/brig","after":"/srv/new"},
                 "github":{"before":"ada/brig","after":null},
                 "kits":{"before":["a"],"after":["b","c"]},
                 "setup_script":{"before":null,"after":"/srv/setup"},
                 "github_token_command":{"before":"pass a","after":"pass b"}}'),
             (20, 'socket', '{"kind":"repository_removed","name":"brig"}'),
             (21, 'socket', '{"kind":"task_edited","task_id":1,
                 "repository":{"before":"brig","after":null}}'),
             (22, 'socket', '{"kind":"task_sent_back","task_id":1,"verdict_id":9,"worker":"ada",
                 "attachment_id":2}'),
             (23, 'board', '{"kind":"task_rejected","task_id":1,"verdict_id":9,"worker":"ada",
                 "reason":null}'),
             (24, 'board', '{"kind":"task_approved","task_id":1,"verdict_id":9,"worker":"ada",
                 "commits":[{"change":"api",
                     "commit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}')"#;

    fn guidance_and_decisions() -> [Change; 4] {
        let guided = Change::GuidanceAdded {
            task_id: 1,
            attachment_id: 2,
        };
        let worker = || "ada".to_owned();
        let sent_back = Change::TaskSentBack {
            task_id: 1,
            verdict_id: 9,
            worker: worker(),
            attachment_id: 2,
        };
        let rejected = Change::TaskRejected {
            task_id: 1,
            verdict_id: 9,
            worker: worker(),
            reason: None,
        };
        let stated = ChangeInVerdict {
            commit: Some("a".repeat(40).parse().unwrap()),
            should_be_read: false,
            files: Vec::new(),
            causes: [].into(),
        };
        let approved = Change::TaskApproved {
            task_id: 1,
            verdict_id: 9,
            worker: worker(),
            commits: CoveredCommits::of([(&"api".to_owned().try_into().unwrap(), &stated)])
                .unwrap(),
        };
        [guided, sent_back, rejected, approved]
    }

    fn watched_path_changes() -> [Change; 4] {
        let repository = || "brig".to_owned();
        let own = || ("docs/**".to_owned(), "Rules".to_owned());
        let default = || "Procfile".to_owned();
        let ((pattern, label), (removed, its_label)) = (own(), own());
        [
            Change::WatchedPathAdded {
                repository: repository(),
                pattern,
                label,
            },
            Change::WatchedPathRemoved {
                repository: repository(),
                pattern: removed,
                label: its_label,
            },
            Change::DefaultWatchedPathSwitchedOff {
                repository: repository(),
                pattern: default(),
            },
            Change::DefaultWatchedPathSwitchedOn {
                repository: repository(),
                pattern: default(),
            },
        ]
    }

    fn repository_changes() -> [Change; 3] {
        let edited = EditedRepository {
            name: "brig".into(),
            path: Some(Edited {
                before: "/srv/brig".into(),
                after: "/srv/new".into(),
            }),
            github: Some(Edited {
                before: Some("ada/brig".into()),
                after: None,
            }),
            kits: Some(Edited {
                before: vec!["a".into()],
                after: vec!["b".into(), "c".into()],
            }),
            setup_script: Some(Edited {
                before: None,
                after: Some("/srv/setup".into()),
            }),
            github_token_command: Some(Edited {
                before: Some("pass a".into()),
                after: Some("pass b".into()),
            }),
        };
        let moved = EditedTask {
            task_id: 1,
            repository: Some(Edited {
                before: Some("brig".into()),
                after: None,
            }),
            ..EditedTask::default()
        };
        let name = "brig".into();
        [
            Change::RepositoryEdited(edited.into()),
            Change::RepositoryRemoved { name },
            Change::TaskEdited(moved.into()),
        ]
    }

    fn edited_in_every_field() -> EditedTask {
        EditedTask {
            task_id: 1,
            title: Some(Edited {
                before: "Look".into(),
                after: "Look again".into(),
            }),
            description: Some(Edited {
                before: None,
                after: Some("Why?".into()),
            }),
            ticket: Some(Edited {
                before: Some("ENG-1".into()),
                after: None,
            }),
            is_part_of_ticket: Some(Edited {
                before: true,
                after: false,
            }),
            minimum_risk: Some(Edited {
                before: Some(RiskLevel::Medium),
                after: None,
            }),
            priority: Some(Edited {
                before: Priority::Normal,
                after: Priority::High,
            }),
            depends_on: Some(Edited {
                before: vec![2, 3],
                after: vec![],
            }),
            repository: None,
        }
    }

    #[tokio::test]
    async fn who_asked_first_writes_first() {
        let served = served(Clock::system()).await;
        let store = &served.coordinator.store;
        let writing = store.begin_change().await.unwrap();
        let mut waits = pin!(store.begin_change());
        let mut context = Context::from_waker(Waker::noop());
        assert!(waits.as_mut().poll(&mut context).is_pending());
        writing.commit().await.unwrap();
        let mut comes_later = pin!(store.begin_change());
        assert!(comes_later.as_mut().poll(&mut context).is_pending());
        waits.await.unwrap().commit().await.unwrap();
        comes_later.await.unwrap();
    }

    #[tokio::test]
    async fn what_was_recorded_once_can_be_read_for_good() {
        let directory = tempfile::tempdir().unwrap();
        let paths = Paths::under(directory.path());
        fs::create_dir(paths.data_directory()).unwrap();
        let store = Store::open(&paths).await.unwrap();
        sqlx::query(ONE_OF_EACH_KIND)
            .execute(&store.pool)
            .await
            .unwrap();
        let entry = |at, door, change| HostSideChange {
            dropped_at: None,
            at: Timestamp::from_millisecond(at).unwrap(),
            door,
            change,
        };
        let name = || "ada".to_owned();
        let created = Change::ProjectCreated { name: "web".into() };
        let renamed = Change::ProjectRenamed {
            old_name: "web".into(),
            new_name: "site".into(),
        };
        let added = Change::TaskAdded {
            task_id: 1,
            project: "site".into(),
            title: "Look".into(),
        };
        let registered = Change::RepositoryAdded {
            name: "brig".into(),
            path: "/srv/brig".into(),
        };
        let released = Change::TaskReleased {
            task_id: 1,
            worker: "ada".into(),
            reason: None,
        };
        let cancelled = Change::TaskCancelled {
            task_id: 1,
            worker: None,
            reason: Some("No".into()),
        };
        let [guided, sent_back, rejected, approved] = guidance_and_decisions();
        let edited_in_nothing_known = EditedTask {
            task_id: 1,
            ..EditedTask::default()
        };
        let marked = Change::FollowUpMarked {
            follow_up_id: 2,
            task_id: 1,
            became_task_id: Some(3),
        };
        let unmarked = Change::FollowUpUnmarked {
            follow_up_id: 2,
            task_id: 1,
        };
        let [path_added, path_removed, switched_off, switched_on] = watched_path_changes();
        let [repository_edited, repository_removed, task_moved] = repository_changes();
        assert_eq!(
            store.history(&HistoryFilter::default()).await.unwrap(),
            [
                entry(1, Door::Socket, created),
                entry(2, Door::Board, renamed),
                entry(3, Door::Socket, added),
                entry(4, Door::Socket, released),
                entry(5, Door::Board, cancelled),
                entry(6, Door::Socket, registered),
                entry(7, Door::Socket, Change::WorkerRegistered { name: name() }),
                entry(8, Door::Socket, Change::WorkerConfirmed { name: name() }),
                entry(
                    9,
                    Door::Socket,
                    Change::WorkerRemoved {
                        name: name(),
                        task_id: None
                    }
                ),
                entry(
                    10,
                    Door::Board,
                    Change::TaskEdited(edited_in_every_field().into())
                ),
                entry(
                    11,
                    Door::Socket,
                    Change::TaskEdited(edited_in_nothing_known.into())
                ),
                entry(12, Door::Socket, marked),
                entry(13, Door::Board, unmarked),
                entry(14, Door::Socket, guided),
                entry(15, Door::Socket, path_added),
                entry(16, Door::Socket, path_removed),
                entry(17, Door::Socket, switched_off),
                entry(18, Door::Socket, switched_on),
                entry(19, Door::Socket, repository_edited),
                entry(20, Door::Socket, repository_removed),
                entry(21, Door::Socket, task_moved),
                entry(22, Door::Socket, sent_back),
                entry(23, Door::Board, rejected),
                entry(24, Door::Board, approved),
            ]
        );
    }
}
