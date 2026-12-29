use brig_domain::HistoryFilter;
use jiff::Timestamp;
use sqlx::query;
use sqlx::sqlite::{SqliteConnection, SqliteTransaction};
use sqlx::types::Json;

use super::Store;
use crate::{Change, Door, HostSideChange, StoreError};

impl Store {
    pub(super) async fn begin_change(&self) -> Result<SqliteTransaction<'static>, sqlx::Error> {
        self.pool.begin_with("BEGIN IMMEDIATE").await
    }

    pub async fn history(&self, filter: &HistoryFilter) -> Result<Vec<HostSideChange>, StoreError> {
        let since = filter.since.map(Timestamp::as_millisecond);
        query!(
            r#"SELECT at_ms, door AS "door: Door", change AS "change: Json<Change>"
             FROM host_side_changes WHERE ?1 IS NULL OR at_ms >= ?1 ORDER BY id"#,
            since
        )
        .try_map(|row| {
            Ok(HostSideChange {
                at: Timestamp::from_millisecond(row.at_ms)
                    .map_err(|error| sqlx::Error::Decode(error.into()))?,
                door: row.door,
                change: row.change.0,
            })
        })
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::Read)
    }
}

pub async fn record_change(
    connection: &mut SqliteConnection,
    at: Timestamp,
    door: Door,
    change: Change,
) -> Result<(), sqlx::Error> {
    let at = at.as_millisecond();
    let change = Json(change);
    query!(
        "INSERT INTO host_side_changes (at_ms, door, change) VALUES (?1, ?2, ?3)",
        at,
        door,
        change
    )
    .execute(connection)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::Paths;

    #[tokio::test]
    async fn what_was_recorded_once_can_be_read_for_good() {
        let directory = tempfile::tempdir().unwrap();
        let paths = Paths::under(directory.path());
        fs::create_dir(paths.data_directory()).unwrap();
        let store = Store::open(&paths).await.unwrap();
        sqlx::query(
            r#"INSERT INTO host_side_changes (at_ms, door, change) VALUES
             (1, 'socket', '{"kind":"project_created","name":"web"}'),
             (2, 'board', '{"kind":"project_renamed","old_name":"web","new_name":"site"}')"#,
        )
        .execute(&store.pool)
        .await
        .unwrap();
        let entry = |at, door, change| HostSideChange {
            at: Timestamp::from_millisecond(at).unwrap(),
            door,
            change,
        };
        let created = Change::ProjectCreated { name: "web".into() };
        let renamed = Change::ProjectRenamed {
            old_name: "web".into(),
            new_name: "site".into(),
        };
        assert_eq!(
            store.history(&HistoryFilter::default()).await.unwrap(),
            [
                entry(1, Door::Socket, created),
                entry(2, Door::Board, renamed),
            ]
        );
    }
}
