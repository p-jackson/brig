mod attachments;
mod board_sessions;
mod changes;
mod claims;
mod moves;
mod projects;
mod refusals;
mod repositories;
mod tasks;

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use brig_domain::TokenHash;
use jiff::Timestamp;
use sqlx::migrate::{Migrate, MigrateError, Migrator};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection, SqliteJournalMode};
use sqlx::{SqlitePool, query};

use self::repositories::repository_id;
use crate::{NewWorker, Paths, RegisterWorkerError, Unknown};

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
    pool: SqlitePool,
}

pub struct StoredWorker {
    pub id: i64,
    pub name: String,
    pub repository_name: Option<String>,
    pub token_hash: TokenHash,
    pub port: u16,
    pub brig_worker_version: String,
    pub kit_hash: String,
    pub is_confirmed: bool,
    pub last_check_in_at: Option<Timestamp>,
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
        let pool = SqlitePool::connect_with(options)
            .await
            .map_err(|source| StoreError::Open { path, source })?;
        let store = Self { pool };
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
        let mut connection = self.pool.acquire().await.map_err(|source| {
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
        migrations.run(&self.pool).await.map_err(could_not_migrate)
    }

    pub async fn record_start(&self, at: Timestamp) -> Result<i64, StoreError> {
        let at = at.as_millisecond();
        let inserted = query!(
            "INSERT INTO coordinator_runs (started_at_ms, last_alive_at_ms) VALUES (?1, ?1)",
            at
        )
        .execute(&self.pool)
        .await?;
        Ok(inserted.last_insert_rowid())
    }

    pub async fn record_alive(&self, run: i64, at: Timestamp) -> Result<(), StoreError> {
        let at = at.as_millisecond();
        query!(
            "UPDATE coordinator_runs SET last_alive_at_ms = max(last_alive_at_ms, ?1) WHERE id = ?2",
            at,
            run
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn record_wake(&self, run: i64, at: Timestamp) -> Result<(), StoreError> {
        let at = at.as_millisecond();
        query!(
            "INSERT INTO coordinator_wakes (run_id, woke_at_ms) VALUES (?1, ?2)
             ON CONFLICT DO NOTHING",
            run,
            at
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn add_pending_worker(
        &self,
        worker: &NewWorker,
        token_hash: &TokenHash,
        port: u16,
    ) -> Result<i64, RegisterWorkerError> {
        let mut transaction = self.begin_change().await.map_err(StoreError::Write)?;
        let repository = match &worker.repository_name {
            None => None,
            Some(name) => Some(
                repository_id(&mut transaction, name)
                    .await
                    .map_err(StoreError::Read)?
                    .ok_or_else(|| Unknown::Repository(name.clone()))?,
            ),
        };
        let token_hash = &token_hash.as_bytes()[..];
        let inserted = query!(
            "INSERT INTO workers
                 (name, repository_id, token_hash, port, brig_worker_version, kit_hash)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (name) DO NOTHING",
            worker.name,
            repository,
            token_hash,
            port,
            worker.brig_worker_version,
            worker.kit_hash
        )
        .execute(&mut *transaction)
        .await
        .map_err(StoreError::Write)?;
        if inserted.rows_affected() == 0 {
            return Err(RegisterWorkerError::NameTaken(worker.name.clone()));
        }
        transaction.commit().await.map_err(StoreError::Write)?;
        Ok(inserted.last_insert_rowid())
    }

    pub async fn confirm_worker(&self, name: &str, at: Timestamp) -> Result<bool, StoreError> {
        let at = at.as_millisecond();
        let updated = query!(
            "UPDATE workers SET confirmed_at_ms = coalesce(confirmed_at_ms, ?) WHERE name = ?",
            at,
            name
        )
        .execute(&self.pool)
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    pub async fn workers(&self) -> Result<Vec<StoredWorker>, StoreError> {
        query!(
            r#"SELECT workers.id AS "id!", workers.name, repositories.name AS "repository_name?",
                   token_hash AS "token_hash: [u8; 32]", port AS "port: u16", brig_worker_version,
                   kit_hash, confirmed_at_ms, last_check_in_at_ms
               FROM workers LEFT JOIN repositories ON repositories.id = workers.repository_id
               ORDER BY workers.name"#
        )
        .try_map(|row| {
            Ok(StoredWorker {
                id: row.id,
                name: row.name,
                repository_name: row.repository_name,
                token_hash: TokenHash::from_bytes(row.token_hash),
                port: row.port,
                brig_worker_version: row.brig_worker_version,
                kit_hash: row.kit_hash,
                is_confirmed: row.confirmed_at_ms.is_some(),
                last_check_in_at: row
                    .last_check_in_at_ms
                    .map(Timestamp::from_millisecond)
                    .transpose()
                    .map_err(|error| sqlx::Error::Decode(error.into()))?,
            })
        })
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::Read)
    }

    #[cfg(test)]
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn close(&self) {
        self.pool.close().await;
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

    use sqlx::migrate::{Migration, MigrationType};
    use sqlx::{Connection, SqlSafeStr, query_as, query_scalar};
    use tempfile::TempDir;

    use super::*;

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
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(mode, "wal");
        let foreign_keys: bool = query_scalar("PRAGMA foreign_keys")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(foreign_keys);
        let not_strict: Vec<String> = query_scalar(
            "SELECT name FROM pragma_table_list
             WHERE schema = 'main' AND NOT strict
             AND name NOT LIKE 'sqlite_%' AND name <> '_sqlx_migrations'",
        )
        .fetch_all(&store.pool)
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
