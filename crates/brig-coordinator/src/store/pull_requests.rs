use std::collections::{BTreeMap, HashMap};

use brig_domain::{ChangeKey, GitHubRepository, PullRequest, TaskId};
use sqlx::query;
use sqlx::sqlite::SqliteConnection;

use super::moves::undecodable;
use crate::OpenedPullRequest;

pub async fn insert(
    connection: &mut SqliteConnection,
    id: i64,
    opened: &BTreeMap<ChangeKey, PullRequest>,
) -> Result<(), sqlx::Error> {
    for (change, pull_request) in opened {
        let (change, url) = (change.as_str(), pull_request.url.to_string());
        let (branch, head) = (pull_request.branch.as_str(), pull_request.head.as_str());
        query!(
            "INSERT INTO pull_requests (move_id, change_key, url, branch, head)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            id,
            change,
            url,
            branch,
            head
        )
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

pub async fn opened_by(
    connection: &mut SqliteConnection,
    id: i64,
) -> Result<BTreeMap<ChangeKey, PullRequest>, sqlx::Error> {
    query!(
        "SELECT change_key, url, branch, head FROM pull_requests WHERE move_id = ?1",
        id
    )
    .try_map(|row| {
        let pull_request = PullRequest {
            url: row.url.parse().map_err(undecodable)?,
            branch: row.branch.parse().map_err(undecodable)?,
            head: row.head.parse().map_err(undecodable)?,
        };
        Ok((
            row.change_key.try_into().map_err(undecodable)?,
            pull_request,
        ))
    })
    .fetch_all(connection)
    .await
    .map(|opened| opened.into_iter().collect())
}

pub async fn repository_on_github(
    connection: &mut SqliteConnection,
    task: TaskId,
) -> Result<GitHubRepository, sqlx::Error> {
    query!(
        r#"SELECT github_owner AS "owner!", github_name AS "name!"
           FROM tasks JOIN repositories ON repositories.id = tasks.repository_id
           WHERE tasks.id = ?1 AND github_owner IS NOT NULL AND github_name IS NOT NULL"#,
        task.0
    )
    .map(|row| GitHubRepository {
        owner: row.owner,
        name: row.name,
    })
    .fetch_one(connection)
    .await
}

pub async fn pull_requests_of(
    connection: &mut SqliteConnection,
    project: Option<i64>,
    task_and_its_dependencies: Option<i64>,
) -> Result<HashMap<i64, Vec<OpenedPullRequest>>, sqlx::Error> {
    let rows = query!(
        r#"SELECT claims.task_id, workers.name AS worker, pull_requests.change_key AS change,
               pull_requests.url, pull_requests.branch, pull_requests.head
           FROM pull_requests JOIN moves ON moves.id = pull_requests.move_id
               JOIN claims ON claims.id = moves.claim_id
               JOIN workers ON workers.id = claims.worker_id
               JOIN tasks ON tasks.id = claims.task_id
               JOIN changes ON changes.claim_id = claims.id
                   AND changes.key = pull_requests.change_key
           WHERE (?1 IS NULL OR tasks.project_id = ?1)
               AND (?2 IS NULL OR tasks.id = ?2 OR tasks.id IN
                   (SELECT dependency_id FROM task_dependencies WHERE task_id = ?2))
           ORDER BY changes.position"#,
        project,
        task_and_its_dependencies
    )
    .fetch_all(connection)
    .await?;
    let mut opened: HashMap<i64, Vec<OpenedPullRequest>> = HashMap::new();
    for row in rows {
        opened
            .entry(row.task_id)
            .or_default()
            .push(OpenedPullRequest {
                worker: row.worker,
                change: row.change,
                url: row.url,
                branch: row.branch,
                head: row.head,
            });
    }
    Ok(opened)
}
