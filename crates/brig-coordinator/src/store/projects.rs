use brig_domain::{ProjectName, ProjectRename};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::{query, query_as, query_scalar};

use super::Store;
use super::changes::record_change;
use crate::{Change, ChangeError, Door, Project, StoreError, Unknown};

impl Store {
    pub async fn create_project(
        &self,
        name: &ProjectName,
        at: Timestamp,
        door: Door,
    ) -> Result<(), ChangeError> {
        let mut transaction = self.begin_change().await?;
        refuse_if_taken(&mut transaction, name).await?;
        let text = name.as_str();
        query!("INSERT INTO projects (name) VALUES (?1)", text)
            .execute(&mut *transaction)
            .await?;
        let change = Change::ProjectCreated {
            name: name.to_string(),
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn rename_project(
        &self,
        rename: &ProjectRename,
        at: Timestamp,
        door: Door,
    ) -> Result<(), ChangeError> {
        let ProjectRename { old_name, new_name } = rename;
        let mut transaction = self.begin_change().await?;
        let project = project_id(&mut transaction, old_name)
            .await?
            .ok_or_else(|| Unknown::Project(old_name.clone()))?;
        refuse_if_taken(&mut transaction, new_name).await?;
        let text = new_name.as_str();
        query!("UPDATE projects SET name = ?1 WHERE id = ?2", text, project)
            .execute(&mut *transaction)
            .await?;
        let change = Change::ProjectRenamed {
            old_name: old_name.to_string(),
            new_name: new_name.to_string(),
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn projects(&self) -> Result<Vec<Project>, StoreError> {
        query_as!(Project, "SELECT name FROM projects ORDER BY name")
            .fetch_all(&self.reading)
            .await
            .map_err(StoreError::Read)
    }
}

async fn refuse_if_taken(
    connection: &mut SqliteConnection,
    name: &ProjectName,
) -> Result<(), ChangeError> {
    match project_id(connection, name).await? {
        Some(_) => Err(ChangeError::ProjectNameTaken(name.clone())),
        None => Ok(()),
    }
}

pub async fn project_id(
    connection: &mut SqliteConnection,
    name: &ProjectName,
) -> Result<Option<i64>, sqlx::Error> {
    let name = name.as_str();
    query_scalar!(r#"SELECT id AS "id!" FROM projects WHERE name = ?1"#, name)
        .fetch_optional(connection)
        .await
}
