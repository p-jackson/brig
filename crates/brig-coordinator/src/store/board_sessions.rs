use brig_domain::BoardSecretHash;
use jiff::{SignedDuration, Timestamp};
use sqlx::{query, query_scalar};

use super::Store;
use crate::StoreError;

impl Store {
    pub async fn start_board_session(
        &self,
        secret: &BoardSecretHash,
        at: Timestamp,
    ) -> Result<(), StoreError> {
        let (secret, at) = (&secret.as_bytes()[..], at.as_millisecond());
        let mut change = self.begin_change().await?;
        query!(
            "INSERT INTO board_sessions (secret_hash, started_at_ms, last_used_at_ms)
             VALUES (?1, ?2, ?2)",
            secret,
            at
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(())
    }

    pub async fn use_board_session(
        &self,
        secret: &BoardSecretHash,
        at: Timestamp,
        lasts: SignedDuration,
    ) -> Result<bool, StoreError> {
        let secret = &secret.as_bytes()[..];
        let too_old = (at - lasts).as_millisecond();
        let at = at.as_millisecond();
        let mut change = self.begin_change().await?;
        let used = query!(
            "UPDATE board_sessions SET last_used_at_ms = max(last_used_at_ms, ?1)
             WHERE secret_hash = ?2 AND ended_at_ms IS NULL AND last_used_at_ms > ?3",
            at,
            secret,
            too_old
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(used.rows_affected() > 0)
    }

    pub async fn is_board_session(
        &self,
        secret: &BoardSecretHash,
        at: Timestamp,
        lasts: SignedDuration,
    ) -> Result<bool, StoreError> {
        let secret = &secret.as_bytes()[..];
        let too_old = (at - lasts).as_millisecond();
        query_scalar!(
            r#"SELECT EXISTS (
                 SELECT 1 FROM board_sessions
                 WHERE secret_hash = ?1 AND ended_at_ms IS NULL AND last_used_at_ms > ?2
             ) AS "is_one: bool""#,
            secret,
            too_old
        )
        .fetch_one(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn end_board_sessions(&self, at: Timestamp) -> Result<(), StoreError> {
        let at = at.as_millisecond();
        let mut change = self.begin_change().await?;
        query!(
            "UPDATE board_sessions SET ended_at_ms = ?1 WHERE ended_at_ms IS NULL",
            at
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(())
    }
}
