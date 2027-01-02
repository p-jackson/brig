mod alerts;
mod attachments;
mod bases;
mod board_sessions;
mod changes;
mod claims;
mod decisions;
mod follow_ups;
mod implementing;
mod in_line;
mod moves;
mod packs;
mod progress;
mod projects;
mod pull_requests;
mod read_usage;
mod refusals;
mod reports;
mod repositories;
mod reviews;
mod stuck;
mod task_changes;
mod tasks;
mod tidy_up;
mod usage;
mod verdicts;
mod workers;

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use sqlx::migrate::{Migrate, MigrateError, Migrator};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{SqlitePool, query};

use changes::within_the_longest_wait;

use crate::Paths;

pub use bases::{CheckedBase, UncheckedBase};
pub use packs::RecordedPack;
pub use reports::{BegunReport, Source};
pub use repositories::check_setup_script;
pub use reviews::{KeptCommit, StoredWorktree, ToReview};
pub use workers::StoredWorker;

/// Why the Coordinator could not use its database.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The database could not be opened, or made when it was not there.
    #[error("could not open the database {}", path.display())]
    Open {
        /// The database file.
        path: PathBuf,
        /// What the attempt ended in.
        source: sqlx::Error,
    },
    /// The database holds a migration this build does not know.
    #[error("the database {} was last used by a newer Brig", .0.display())]
    Newer(PathBuf),
    /// The database could not be copied aside, so it was not migrated.
    #[error("could not copy the database aside to {}", path.display())]
    Copy {
        /// The copy.
        path: PathBuf,
        /// What the attempt ended in.
        source: io::Error,
    },
    /// A migration failed. The ones before it stay applied.
    #[error("could not migrate the database {}", path.display())]
    Migrate {
        /// The database file.
        path: PathBuf,
        /// Which migration failed, and why.
        source: MigrateError,
    },
    /// The database could not be read.
    #[error("could not read the database")]
    Read(#[source] sqlx::Error),
    /// The database refused a write.
    #[error("could not write to the database")]
    Write(#[from] sqlx::Error),
}

static MIGRATIONS: Migrator = sqlx::migrate!();
const MIGRATIONS_TABLE: &str = "_sqlx_migrations";

#[derive(Clone)]
pub struct Store {
    writing: SqlitePool,
    reading: SqlitePool,
}

impl Store {
    pub async fn open(paths: &Paths) -> Result<Self, StoreError> {
        Self::open_and_migrate(paths, &MIGRATIONS).await
    }

    async fn open_and_migrate(paths: &Paths, migrations: &Migrator) -> Result<Self, StoreError> {
        let path = paths.database();
        let is_new = !path.exists();
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true);
        let reading = options.clone().pragma("query_only", "ON");
        let writing = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .map_err(|source| StoreError::Open { path, source })?;
        let store = Self {
            writing,
            reading: SqlitePool::connect_lazy_with(reading),
        };
        match store.migrate(paths, migrations, is_new).await {
            Ok(()) => Ok(store),
            Err(error) => {
                store.close().await;
                Err(error)
            }
        }
    }

    async fn migrate(
        &self,
        paths: &Paths,
        migrations: &Migrator,
        is_new: bool,
    ) -> Result<(), StoreError> {
        let path = paths.database();
        let could_not_migrate = |source| StoreError::Migrate {
            path: path.clone(),
            source,
        };
        let mut connection = self.writing.acquire().await.map_err(|source| {
            let path = path.clone();
            StoreError::Open { path, source }
        })?;
        let applied = applied_versions(&mut connection)
            .await
            .map_err(could_not_migrate)?;
        if applied
            .iter()
            .any(|&version| !migrations.version_exists(version))
        {
            return Err(StoreError::Newer(path));
        }
        let first_to_apply = migrations
            .iter()
            .map(|migration| migration.version)
            .find(|version| !applied.contains(version));
        if let Some(version) = first_to_apply
            && !is_new
        {
            let copy = paths.database_before(version);
            copy_aside(&mut connection, &copy)
                .await
                .map_err(|source| StoreError::Copy {
                    path: copy.clone(),
                    source,
                })?;
            tracing::info!(copy = %copy.display(), "copied the database aside before migrating it");
        }
        drop(connection);
        migrations
            .run(&self.writing)
            .await
            .map_err(could_not_migrate)
    }

    pub async fn record_start(&self, at: Timestamp) -> Result<i64, StoreError> {
        let at = at.as_millisecond();
        let mut change = self.begin_change().await?;
        let inserted = query!(
            "INSERT INTO coordinator_runs (started_at_ms, last_alive_at_ms) VALUES (?1, ?1)",
            at
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(inserted.last_insert_rowid())
    }

    pub async fn record_alive(&self, run: i64, at: Timestamp) -> Result<(), StoreError> {
        let at = at.as_millisecond();
        let mut change = self.begin_change().await?;
        query!(
            "UPDATE coordinator_runs SET last_alive_at_ms = max(last_alive_at_ms, ?1) WHERE id = ?2",
            at,
            run
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(())
    }

    pub async fn record_wake(&self, run: i64, at: Timestamp) -> Result<(), StoreError> {
        let at = at.as_millisecond();
        let mut change = self.begin_change().await?;
        query!(
            "INSERT INTO coordinator_wakes (run_id, woke_at_ms) VALUES (?1, ?2)
             ON CONFLICT DO NOTHING",
            run,
            at
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(())
    }

    #[cfg(test)]
    pub fn pool(&self) -> &SqlitePool {
        &self.writing
    }

    #[cfg(test)]
    pub fn reading_pool(&self) -> &SqlitePool {
        &self.reading
    }

    pub async fn close(&self) {
        let _ = within_the_longest_wait(self.writing.acquire()).await;
        self.writing.close().await;
        self.reading.close().await;
    }
}

async fn applied_versions(connection: &mut SqliteConnection) -> Result<Vec<i64>, MigrateError> {
    connection.ensure_migrations_table(MIGRATIONS_TABLE).await?;
    let applied = connection.list_applied_migrations(MIGRATIONS_TABLE).await?;
    Ok(applied
        .into_iter()
        .map(|migration| migration.version)
        .collect())
}

async fn copy_aside(connection: &mut SqliteConnection, copy: &Path) -> io::Result<()> {
    let unfinished = copy.with_extension("unfinished");
    match fs::remove_file(&unfinished) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let target = unfinished
        .to_str()
        .ok_or_else(|| io::Error::other("the path is not UTF-8"))?;
    query!("VACUUM INTO ?1", target)
        .execute(connection)
        .await
        .map_err(io::Error::other)?;
    File::open(&unfinished)?.sync_all()?;
    fs::rename(&unfinished, copy)?;
    copy.parent()
        .map_or(Ok(()), |directory| File::open(directory)?.sync_all())
}

#[cfg(test)]
pub mod tests {
    use std::borrow::Cow;

    use brig_domain::{
        CheckedChange, ChecksResult, CommitId, MoveValues, NewAttachment, NewMove, Stage, TaskId,
        TaskKind, TaskState,
    };
    use brig_proto::worker::{self, AddAttachmentRequest, OpenedRequest};
    use sqlx::migrate::{Migration, MigrationType};
    use sqlx::{Connection, SqlSafeStr, query_as, query_scalar};
    use tempfile::TempDir;

    use super::*;
    use crate::Clock;
    use crate::silence::Listening;

    pub async fn runs(paths: &Paths) -> Vec<(i64, i64)> {
        pairs(
            paths,
            "SELECT started_at_ms, last_alive_at_ms FROM coordinator_runs ORDER BY id",
        )
        .await
    }

    pub async fn wakes(paths: &Paths) -> Vec<(i64, i64)> {
        pairs(
            paths,
            "SELECT run_id, woke_at_ms FROM coordinator_wakes ORDER BY id",
        )
        .await
    }

    async fn pairs(paths: &Paths, sql: &'static str) -> Vec<(i64, i64)> {
        let options = SqliteConnectOptions::new().filename(paths.database());
        let mut connection = SqliteConnection::connect_with(&options).await.unwrap();
        let pairs = query_as(sql).fetch_all(&mut connection).await.unwrap();
        connection.close().await.unwrap();
        pairs
    }

    fn home() -> (TempDir, Paths) {
        let directory = tempfile::tempdir().unwrap();
        let paths = Paths::under(directory.path());
        fs::create_dir(paths.data_directory()).unwrap();
        (directory, paths)
    }

    fn at(millisecond: i64) -> Timestamp {
        Timestamp::from_millisecond(millisecond).unwrap()
    }

    fn next_version() -> i64 {
        1 + MIGRATIONS.iter().map(|known| known.version).max().unwrap()
    }

    fn copy_before_the_next(paths: &Paths) -> String {
        let copy = paths.database_before(next_version());
        copy.file_name().unwrap().to_str().unwrap().to_owned()
    }

    fn with_another(sql: &'static str) -> Migrator {
        let mut migrations: Vec<_> = MIGRATIONS.iter().cloned().collect();
        migrations.push(Migration::new(
            next_version(),
            Cow::Borrowed("another"),
            MigrationType::Simple,
            sql.into_sql_str(),
            false,
        ));
        Migrator::with_migrations(migrations)
    }

    fn files(paths: &Paths) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(paths.data_directory())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn it_writes_ahead_checks_foreign_keys_and_has_strict_tables_only() {
        let (_directory, paths) = home();
        let store = Store::open(&paths).await.unwrap();
        let mode: String = query_scalar("PRAGMA journal_mode")
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(mode, "wal");
        let foreign_keys: bool = query_scalar("PRAGMA foreign_keys")
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert!(foreign_keys);
        let not_strict: Vec<String> = query_scalar(
            "SELECT name FROM pragma_table_list
             WHERE schema = 'main' AND type = 'table' AND NOT strict
             AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations'",
        )
        .fetch_all(store.pool())
        .await
        .unwrap();
        assert_eq!(not_strict, Vec::<String>::new());
    }

    #[tokio::test]
    async fn the_last_alive_time_never_goes_back() {
        let (_directory, paths) = home();
        let store = Store::open(&paths).await.unwrap();
        let run = store.record_start(at(5)).await.unwrap();
        for (alive_at, recorded) in [(3, 5), (9, 9), (7, 9)] {
            store.record_alive(run, at(alive_at)).await.unwrap();
            assert_eq!(runs(&paths).await, [(5, recorded)]);
        }
    }

    #[tokio::test]
    async fn a_start_with_nothing_to_migrate_copies_nothing() {
        let (_directory, paths) = home();
        for _ in 0..2 {
            Store::open(&paths).await.unwrap().close().await;
            assert_eq!(files(&paths), ["brig.db"]);
        }
    }

    #[tokio::test]
    async fn the_database_is_copied_aside_before_a_migration() {
        let (_directory, paths) = home();
        let store = Store::open(&paths).await.unwrap();
        store.record_start(at(5)).await.unwrap();
        let next = with_another("DELETE FROM coordinator_runs");
        let migrated = Store::open_and_migrate(&paths, &next).await.unwrap();
        store.close().await;
        migrated.close().await;
        assert_eq!(runs(&paths).await, []);
        assert_eq!(files(&paths), [&copy_before_the_next(&paths), "brig.db"]);

        fs::copy(paths.database_before(next_version()), paths.database()).unwrap();
        let restored = Store::open(&paths).await.unwrap();
        restored.close().await;
        assert_eq!(runs(&paths).await, [(5, 5)]);
    }

    #[tokio::test]
    async fn a_migration_that_fails_changes_nothing_and_can_be_tried_again() {
        let (_directory, paths) = home();
        let store = Store::open(&paths).await.unwrap();
        store.record_start(at(5)).await.unwrap();
        store.close().await;
        let broken = with_another("DELETE FROM coordinator_runs; SELECT * FROM nowhere");
        for _ in 0..2 {
            let refused = Store::open_and_migrate(&paths, &broken).await;
            assert!(matches!(refused, Err(StoreError::Migrate { .. })));
            assert_eq!(files(&paths), [&copy_before_the_next(&paths), "brig.db"]);
            assert_eq!(runs(&paths).await, [(5, 5)]);
        }
        let mended = with_another("DELETE FROM coordinator_runs");
        let migrated = Store::open_and_migrate(&paths, &mended).await.unwrap();
        migrated.close().await;
        assert_eq!(runs(&paths).await, []);
    }

    const HEAD: &str = "1111111111111111111111111111111111111111";
    const VALUES: &str = r#"{"risk_level":"low","sensitive_areas":[],"custom_sensitive_areas":[],
        "judgement_calls":[],"touches_interface":false}"#;

    async fn before(paths: &Paths, version: i64) -> Store {
        let earlier = MIGRATIONS.iter().filter(|known| known.version < version);
        let earlier = Migrator::with_migrations(earlier.cloned().collect());
        Store::open_and_migrate(paths, &earlier).await.unwrap()
    }

    async fn has_built_a_change(store: &Store) {
        for sql in [
            "INSERT INTO projects VALUES (1, 'web')",
            "INSERT INTO repositories (id, name, path, kits) VALUES (1, 'brig', '/brig', '[]')",
            "INSERT INTO workers (id, name, token_hash, port, brig_worker_version, kit_hash,
                                  confirmed_at_ms, repository_id, checkout)
             VALUES (1, 'ada', zeroblob(32), 15270, '0.1.0', '', 1, 1, '/brig')",
            "INSERT INTO tasks (id, project_id, kind, title, description, is_part_of_ticket,
                                priority, repository_id)
             VALUES (1, 1, 'pull-request', 'One', 'One?', 0, 'normal', 1)",
            "INSERT INTO claims (id, task_id, worker_id, brig_worker_version, kit_hash,
                                 claimed_at_ms, start_confirmed_at_ms)
             VALUES (1, 1, 1, '0.1.0', '', 1, 1)",
            "INSERT INTO attachments (id, task_id, claim_id, label, text_hash, added_at_ms, text)
             VALUES (1, 1, 1, 'plan', zeroblob(32), 1, '- How'),
                    (2, 1, 1, 'evidence', zeroblob(32), 1, '- It works')",
            "INSERT INTO moves (id, claim_id, kind, accepted_at_ms, change_key, base, head)
             VALUES (1, 1, 'plan', 1, NULL, NULL, NULL),
                    (2, 1, 'implement', 2, 'api', ?2, ?2)",
            "INSERT INTO move_attachments VALUES (1, 1), (2, 2)",
            "INSERT INTO changes (claim_id, key, position, declared, base, head, fingerprint)
             VALUES (1, 'api', 0, ?1, ?2, ?2, 'one')",
        ] {
            let inserted = sqlx::query(sql).bind(VALUES).bind(HEAD);
            inserted.execute(store.pool()).await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_task_from_before_checks_and_reviews_goes_on_at_its_checks() {
        let (_directory, paths) = home();
        let old = before(&paths, 27).await;
        has_built_a_change(&old).await;
        old.close().await;

        let store = Store::open(&paths).await.unwrap();
        let mut connection = store.pool().acquire().await.unwrap();
        let kind = TaskKind::PullRequest;
        let progress = progress::progress_of(&mut connection, 1, kind).await;
        let progress = progress.unwrap().unwrap();
        let shown = (progress.stage, progress.round);
        assert_eq!(shown, (Some(Stage::Checks), None));
        drop(connection);
        let head = HEAD.parse().unwrap();
        let mut added = Vec::new();
        for _ in 0..2 {
            let request = AddAttachmentRequest {
                task_id: 1,
                label: worker::AttachmentLabel::Checks.into(),
                text: "- All passed".into(),
                change: None,
            };
            let attachment = NewAttachment::checked(request, 64).unwrap();
            let added_now = store.add_attachment(1, &attachment, 9, at(3)).await;
            let (id, _) = added_now.unwrap();
            added.push(id);
            let checks = NewMove {
                task: TaskId(1),
                values: MoveValues::Checks(CheckedChange {
                    change: "api".to_owned().try_into().unwrap(),
                    commit: CommitId::clone(&head),
                    result: ChecksResult::Pass,
                }),
                attachment: Some(id),
            };
            let accepted = store.make_move(1, &checks, at(4), None).await.unwrap();
            assert_eq!(accepted.round, Some(u32::try_from(added.len()).unwrap()));
            let stage = accepted.progress.and_then(|progress| progress.stage);
            assert_eq!(stage, Some(Stage::SelfReview));
        }
        assert_ne!(added[0], added[1]);
        store.close().await;
    }

    #[tokio::test]
    async fn only_the_lowest_change_from_before_revised_splits_stands_on_a_base_of_its_own() {
        const START: &str = "1111111111111111111111111111111111111111";
        let (_directory, paths) = home();
        let old = before(&paths, 30).await;
        let sql = "INSERT INTO changes VALUES (1, 'schema', 1, ?1, ?2, ?2, 'one'),
                                              (1, 'api', 2, ?1, ?2, ?2, 'two'),
                                              (2, 'web', 1, ?1, NULL, NULL, NULL)";
        let mut connection = old.pool().acquire().await.unwrap();
        for sql in ["PRAGMA foreign_keys = OFF", sql, "PRAGMA foreign_keys = ON"] {
            let done = sqlx::query(sql).bind(VALUES).bind(START);
            done.execute(&mut *connection).await.unwrap();
        }
        drop(connection);
        old.close().await;

        let store = Store::open(&paths).await.unwrap();
        let mut connection = store.pool().acquire().await.unwrap();
        let changes = progress::changes_of_claim(&mut connection, 1).await;
        let changes = changes.unwrap().into_iter();
        let is_due: Vec<_> = changes
            .map(|change| change.commits.unwrap().is_due_again)
            .collect();
        assert_eq!(is_due, [false, false]);
        let lowest: Vec<String> =
            query_scalar("SELECT key FROM changes WHERE built_as_lowest AND dropped_by IS NULL")
                .fetch_all(&mut *connection)
                .await
                .unwrap();
        assert_eq!(lowest, ["schema"]);
        drop(connection);
        store.close().await;
    }

    #[tokio::test]
    async fn a_task_from_before_opened_moves_is_completed_with_its_pull_request() {
        let (_directory, paths) = home();
        let old = before(&paths, 31).await;
        has_built_a_change(&old).await;
        let changes = format!(
            r#"{{"api":{{"commit":"{HEAD}","should_be_read":false,"files":[],"causes":[]}}}}"#
        );
        for sql in [
            "UPDATE repositories SET github_owner = 'ada', github_name = 'brig'",
            "INSERT INTO attachments (id, task_id, claim_id, label, text_hash, added_at_ms, text)
             VALUES (3, 1, 1, 'verdict-reasons', zeroblob(32), 3, '- All is met')",
            "INSERT INTO moves (id, claim_id, kind, accepted_at_ms, recommendation, causes,
                                verdict_changes)
             VALUES (3, 1, 'verdict', 3, 'open', '[]', ?1)",
            "INSERT INTO move_attachments VALUES (3, 3)",
        ] {
            let done = sqlx::query(sql).bind(&changes);
            done.execute(old.pool()).await.unwrap();
        }
        old.close().await;

        let store = Store::open(&paths).await.unwrap();
        let listening = Listening::start(&Clock::system());
        let task = async || store.task(TaskId(1), &listening.silence()).await.unwrap();
        let claim = task().await.summary.claim.unwrap();
        assert_eq!(claim.progress.stage, Some(Stage::Open));
        let url = "https://github.com/ada/brig/pull/7";
        let request = OpenedRequest {
            task_id: 1,
            changes: vec![worker::OpenedChange {
                change: "api".into(),
                url: url.into(),
                branch: "api".into(),
                head: HEAD.into(),
            }],
        };
        let opened = request.try_into().unwrap();
        let accepted = store.make_move(1, &opened, at(4), None).await.unwrap();
        assert_eq!(accepted.progress, None);
        let summary = task().await.summary;
        assert_eq!(summary.state, TaskState::Complete);
        assert_eq!(summary.pull_requests.len(), 1);
        assert_eq!(summary.pull_requests[0].url, url);
        store.close().await;
    }

    #[tokio::test]
    async fn a_database_from_a_newer_brig_is_refused_and_not_copied() {
        let (_directory, paths) = home();
        let newer = with_another("CREATE TABLE later (id INTEGER PRIMARY KEY) STRICT");
        let store = Store::open_and_migrate(&paths, &newer).await.unwrap();
        store.close().await;
        let refused = Store::open(&paths).await;
        assert!(matches!(refused, Err(StoreError::Newer(_))));
        assert_eq!(files(&paths), ["brig.db"]);
    }
}
