use std::path::PathBuf;

use sqlx::{query, query_scalar};

use super::Store;
use crate::StoreError;
use crate::packs::FetchedPack;

pub struct RecordedPack {
    pub id: i64,
    pub checkout: PathBuf,
    pub name: String,
    pub modified_at_ms: i64,
}

impl Store {
    pub async fn record_packs(&self, claim: i64, packs: &[FetchedPack]) -> Result<(), StoreError> {
        if packs.is_empty() {
            return Ok(());
        }
        let mut change = self.begin_change().await?;
        for pack in packs {
            let (name, modified_at) = (pack.name.as_str(), pack.modified_at.as_millisecond());
            query!(
                "INSERT INTO fetched_packs (claim_id, name, modified_at_ms) VALUES (?1, ?2, ?3)",
                claim,
                name,
                modified_at
            )
            .execute(&mut *change)
            .await?;
        }
        change.commit().await?;
        Ok(())
    }

    pub async fn packs_to_tidy(&self) -> Result<Vec<RecordedPack>, StoreError> {
        query!(
            r#"SELECT fetched_packs.id, fetched_packs.name, modified_at_ms, workers.checkout AS "checkout!"
               FROM fetched_packs JOIN claims ON claims.id = fetched_packs.claim_id
                   JOIN workers ON workers.id = claims.worker_id
               WHERE claims.tidied_at_ms IS NOT NULL AND workers.checkout IS NOT NULL
               ORDER BY workers.checkout, fetched_packs.id"#
        )
        .map(|row| RecordedPack {
            id: row.id,
            checkout: row.checkout.into(),
            name: row.name,
            modified_at_ms: row.modified_at_ms,
        })
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn commits_of_untidied_claims(&self) -> Result<Vec<String>, StoreError> {
        query_scalar!(
            r#"SELECT base AS "id!" FROM moves JOIN claims ON claims.id = claim_id
                   WHERE tidied_at_ms IS NULL AND base IS NOT NULL
               UNION SELECT head FROM moves JOIN claims ON claims.id = claim_id
                   WHERE tidied_at_ms IS NULL AND head IS NOT NULL"#
        )
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn checkouts_with_sandboxes(&self) -> Result<Vec<PathBuf>, StoreError> {
        query!(
            r#"SELECT DISTINCT checkout AS "checkout!" FROM workers
               WHERE name_freed_at_ms IS NULL AND checkout IS NOT NULL"#
        )
        .map(|row| PathBuf::from(row.checkout))
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn forget_packs(&self, ids: &[i64]) -> Result<(), StoreError> {
        let mut change = self.begin_change().await?;
        for id in ids {
            query!("DELETE FROM fetched_packs WHERE id = ?1", id)
                .execute(&mut *change)
                .await?;
        }
        change.commit().await?;
        Ok(())
    }
}
