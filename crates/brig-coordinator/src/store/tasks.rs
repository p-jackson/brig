use brig_domain::{
    ClaimId, HeldUp, NewTask, NewTasks, NotAName, RiskLevel, ShownClaim, TaskAndReason, TaskEdit,
    TaskEnd, TaskFields, TaskFilter, TaskId, TaskKind, TaskState,
};
use jiff::Timestamp;
use sqlx::sqlite::{SqliteConnection, SqliteExecutor};
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::attachments::of_task_and_reports_of_its_dependencies;
use super::changes::record_change;
use super::claims::end_claim;
use super::decisions::{approved, sent_back, was_approval_dropped};
use super::follow_ups::{follow_up_to_add_from, mark};
use super::in_line::PullRequestDependencies;
use super::moves::undecodable;
use super::progress::marked_progress_of;
use super::projects::project_id;
use super::pull_requests::pull_requests_of;
use super::reports::reports_of_task_and_its_dependencies;
use super::repositories::repository_to_work_in;
use super::stuck::stuck_reasons;
use super::task_changes::{changes_of, dropped_changes_of};
use super::verdicts::{causes_waited_for, verdict_on, worker_waiting_for_review};
use crate::claims::ClaimEnd;
use crate::silence::Silence;
use crate::{
    AddedTasks, Attachment, Change, ChangeError, Claim, Dependency, Door, EditedTask, ReadError,
    Report, Task, TaskSummary, Unknown,
};

struct Origin {
    project: i64,
    repository: Option<i64>,
    follow_up: Option<Attachment>,
}

impl Store {
    pub async fn add_tasks(
        &self,
        tasks: &NewTasks,
        at: Timestamp,
        door: Door,
    ) -> Result<(AddedTasks, Vec<TaskId>), ChangeError> {
        let mut transaction = self.begin_change().await?;
        let mut origins = Vec::with_capacity(tasks.tasks.len());
        for task in &tasks.tasks {
            let origin = origin_of(&mut transaction, task).await;
            origins.push(origin.map_err(|error| error.in_task(task.key.as_ref()))?);
        }
        let came_from = origins
            .iter()
            .filter_map(|origin| origin.follow_up.as_ref());
        let came_from = came_from.map(|follow_up| follow_up.task).collect();
        let mut ids = Vec::with_capacity(tasks.tasks.len());
        for (task, origin) in tasks.tasks.iter().zip(origins) {
            let id = insert(&mut transaction, task, &origin).await?;
            let change = Change::TaskAdded {
                task_id: id.0,
                project: task.project.to_string(),
                title: task.title.clone(),
            };
            record_change(&mut transaction, at, door, change).await?;
            if let Some(follow_up) = origin.follow_up {
                mark(&mut transaction, &follow_up, Some(id), at, door).await?;
            }
            ids.push(id);
        }
        for (task, &id) in tasks.tasks.iter().zip(&ids) {
            let of_this_call = tasks.tasks.iter().zip(&ids).filter(|(other, _)| {
                let key = other.key.as_ref();
                key.is_some_and(|key| task.depends_on_keys.contains(key))
            });
            let dependencies = of_this_call.map(|(_, id)| id).chain(&task.depends_on);
            for &dependency in dependencies {
                insert_dependency(&mut transaction, id, dependency).await?;
            }
        }
        let dependencies = PullRequestDependencies::read(&mut transaction, &ids).await?;
        transaction.commit().await?;
        let not_in_line = dependencies.not_in_line();
        Ok((AddedTasks { ids, not_in_line }, came_from))
    }

    pub async fn edit_task(
        &self,
        edit: &TaskEdit,
        silence: &Silence<'_>,
        door: Door,
    ) -> Result<(), ChangeError> {
        let id = edit.task;
        let mut transaction = self.begin_change().await?;
        let task = task(&mut transaction, silence, id)
            .await?
            .ok_or(Unknown::Task(id))?;
        match task.summary.state {
            TaskState::Blocked | TaskState::Ready => {}
            TaskState::Claimed | TaskState::WaitingForReview => {
                return Err(ChangeError::TaskClaimed(id));
            }
            state @ (TaskState::Complete | TaskState::Cancelled) => {
                return Err(ChangeError::TaskEnded { task: id, state });
            }
        }
        let repository = task.summary.repository.map(|name| name.parse());
        let before = TaskFields {
            repository: repository
                .transpose()
                .map_err(|error: NotAName| sqlx::Error::Decode(error.into()))?,
            title: task.summary.title,
            description: task.description,
            ticket: task.summary.ticket,
            is_part_of_ticket: task.summary.is_part_of_ticket,
            minimum_risk: task.summary.minimum_risk,
            priority: task.summary.priority,
            depends_on: task.summary.depends_on.into_iter().collect(),
        };
        let mut not_there = edit.no_longer_depends_on.difference(&before.depends_on);
        if let Some(&dependency) = not_there.next() {
            return Err(if has_task(&mut *transaction, dependency).await? {
                let task = id;
                ChangeError::NotADependency { task, dependency }
            } else {
                Unknown::Task(dependency).into()
            });
        }
        let after = edit.after(task.summary.kind, &before)?;
        if after == before {
            return Ok(());
        }
        let project = query_scalar!("SELECT project_id FROM tasks WHERE id = ?1", id.0)
            .fetch_one(&mut *transaction)
            .await?;
        for &dependency in after.depends_on.difference(&before.depends_on) {
            let name = &task.summary.project;
            check_project_of_dependency(&mut transaction, dependency, project, name).await?;
            if depends_on(&mut transaction, dependency, id).await? {
                let task = id;
                return Err(ChangeError::DependencyCycle { task, dependency });
            }
        }
        let name = after.repository.as_ref();
        let repository = repository_to_work_in(&mut transaction, task.summary.kind, name).await?;
        update(&mut transaction, id, &after, repository).await?;
        for &dependency in before.depends_on.difference(&after.depends_on) {
            delete_dependency(&mut transaction, id, dependency).await?;
        }
        for &dependency in after.depends_on.difference(&before.depends_on) {
            insert_dependency(&mut transaction, id, dependency).await?;
        }
        let change = Change::TaskEdited(EditedTask::between(id, before, after).into());
        record_change(&mut transaction, silence.now, door, change).await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn cancel_task(
        &self,
        cancel: &TaskAndReason,
        silence: &Silence<'_>,
        door: Door,
    ) -> Result<Option<i64>, ChangeError> {
        let (id, reason, at) = (cancel.task, &cancel.reason, silence.now);
        let mut transaction = self.begin_change().await?;
        let task = summary(&mut transaction, silence, id).await?;
        if let state @ (TaskState::Complete | TaskState::Cancelled) = task.state {
            return Err(ChangeError::TaskEnded { task: id, state });
        }
        let waited = worker_waiting_for_review(&mut transaction, id).await?;
        end_claim(&mut transaction, id, Some(ClaimEnd::Cancelled), at).await?;
        end_as_cancelled(&mut transaction, id, reason.as_deref(), at).await?;
        let change = Change::TaskCancelled {
            task_id: id.0,
            worker: task.claim.map(|claim| claim.worker),
            reason: reason.clone(),
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(waited)
    }

    pub async fn release_task(
        &self,
        release: &TaskAndReason,
        silence: &Silence<'_>,
        door: Door,
    ) -> Result<Option<i64>, ChangeError> {
        self.release(release, None, silence, door).await
    }

    pub async fn release_claim(
        &self,
        release: &TaskAndReason,
        claim: ShownClaim,
        silence: &Silence<'_>,
    ) -> Result<Option<i64>, ChangeError> {
        self.release(release, Some(claim), silence, Door::Board)
            .await
    }

    async fn release(
        &self,
        release: &TaskAndReason,
        shown: Option<ShownClaim>,
        silence: &Silence<'_>,
        door: Door,
    ) -> Result<Option<i64>, ChangeError> {
        let (id, reason, at) = (release.task, &release.reason, silence.now);
        let mut transaction = self.begin_change().await?;
        let task = summary(&mut transaction, silence, id).await?;
        let Some(claim) = task.claim else {
            let state = task.state;
            return Err(ChangeError::TaskNotClaimed { task: id, state });
        };
        if let Some(shown) = shown {
            let worker = claim.worker.clone();
            if claim.id != shown.id {
                return Err(ChangeError::NotTheCurrentClaim { task: id, worker });
            }
            if !shown.held_up.still_stands(claim.held_up) {
                return Err(ChangeError::NoLongerHeldUp { task: id, worker });
            }
        }
        let waited = worker_waiting_for_review(&mut transaction, id).await?;
        end_claim(&mut transaction, id, Some(ClaimEnd::Released), at).await?;
        let change = Change::TaskReleased {
            task_id: id.0,
            worker: claim.worker,
            reason: reason.clone(),
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(waited)
    }

    pub async fn tasks(
        &self,
        filter: &TaskFilter,
        silence: &Silence<'_>,
    ) -> Result<Vec<TaskSummary>, ReadError> {
        let mut transaction = self.reading.begin().await?;
        let project = match &filter.project {
            None => None,
            Some(name) => Some(
                project_id(&mut transaction, name)
                    .await?
                    .ok_or_else(|| Unknown::Project(name.clone()))?,
            ),
        };
        let mut tasks = summaries(&mut transaction, silence, project, None).await?;
        tasks.retain(|task| filter.state.is_none_or(|state| state == task.state));
        Ok(tasks)
    }

    pub async fn task(&self, id: TaskId, silence: &Silence<'_>) -> Result<Task, ReadError> {
        let mut transaction = self.reading.begin().await?;
        let task = task(&mut transaction, silence, id).await?;
        Ok(task.ok_or(Unknown::Task(id))?)
    }
}

pub async fn task(
    connection: &mut SqliteConnection,
    silence: &Silence<'_>,
    id: TaskId,
) -> Result<Option<Task>, sqlx::Error> {
    let mut tasks = summaries(connection, silence, None, Some(id)).await?;
    let Some(summary) = tasks.extract_if(.., |task| task.id == id).next() else {
        return Ok(None);
    };
    let texts = query!(
        "SELECT description, cancel_reason FROM tasks WHERE id = ?1",
        id.0
    )
    .fetch_one(&mut *connection)
    .await?;
    let stuck_reasons = stuck_reasons(connection, id).await?;
    let changes = changes_of(connection, id).await?;
    let dropped_changes = dropped_changes_of(connection, id).await?;
    let verdict = verdict_on(connection, id, &changes).await?;
    let attachments = of_task_and_reports_of_its_dependencies(connection, id).await?;
    let mut reports = reports_of_task_and_its_dependencies(connection, id).await?;
    let mut report_on = |task: TaskId| {
        let stored = reports.remove(&task.0)?;
        let mut its_own = attachments.iter();
        let attachment = its_own.find(|attachment| attachment.id.0 == stored.attachment)?;
        Some(Report {
            attachment: attachment.clone(),
            commit: stored.commit,
            branch: stored.branch,
        })
    };
    let report = report_on(id);
    let dependencies = tasks
        .into_iter()
        .map(|task| {
            let report = report_on(task.id);
            Dependency { task, report }
        })
        .collect();
    let mut attachments = attachments;
    attachments.retain(|attachment| attachment.task == id);
    Ok(Some(Task {
        summary,
        description: texts.description,
        dependencies,
        attachments,
        cancel_reason: texts.cancel_reason,
        stuck_reasons,
        changes,
        dropped_changes,
        verdict,
        report,
    }))
}

pub async fn summary(
    connection: &mut SqliteConnection,
    silence: &Silence<'_>,
    id: TaskId,
) -> Result<TaskSummary, ChangeError> {
    let tasks = summaries(connection, silence, None, Some(id)).await?;
    let task = tasks.into_iter().find(|task| task.id == id);
    Ok(task.ok_or(Unknown::Task(id))?)
}

async fn origin_of(
    connection: &mut SqliteConnection,
    task: &NewTask,
) -> Result<Origin, ChangeError> {
    let project = project_to_add_to(connection, task).await?;
    let repository = repository_to_work_in(connection, task.kind, task.repository.as_ref()).await?;
    let follow_up = match task.follow_up {
        None => None,
        Some(id) => Some(follow_up_to_add_from(connection, id).await?),
    };
    Ok(Origin {
        project,
        repository,
        follow_up,
    })
}

async fn project_to_add_to(
    connection: &mut SqliteConnection,
    task: &NewTask,
) -> Result<i64, ChangeError> {
    let project = project_id(connection, &task.project)
        .await?
        .ok_or_else(|| Unknown::Project(task.project.clone()))?;
    for &dependency in &task.depends_on {
        let name = task.project.to_string();
        check_project_of_dependency(connection, dependency, project, &name).await?;
    }
    Ok(project)
}

async fn check_project_of_dependency(
    connection: &mut SqliteConnection,
    dependency: TaskId,
    project: i64,
    project_name: &str,
) -> Result<(), ChangeError> {
    let its_project = query_scalar!("SELECT project_id FROM tasks WHERE id = ?1", dependency.0)
        .fetch_optional(connection)
        .await?
        .ok_or(Unknown::Task(dependency))?;
    if its_project == project {
        return Ok(());
    }
    Err(ChangeError::DependencyInAnotherProject {
        dependency,
        project: project_name.into(),
    })
}

async fn depends_on(
    connection: &mut SqliteConnection,
    task: TaskId,
    other: TaskId,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"WITH RECURSIVE needed (id) AS (
               SELECT ?1
               UNION
               SELECT dependency_id FROM task_dependencies JOIN needed ON task_id = needed.id
           )
           SELECT EXISTS (SELECT 1 FROM needed WHERE id = ?2) AS "exists!: bool""#,
        task.0,
        other.0
    )
    .fetch_one(connection)
    .await
}

async fn update(
    connection: &mut SqliteConnection,
    task: TaskId,
    fields: &TaskFields,
    repository: Option<i64>,
) -> Result<(), sqlx::Error> {
    let minimum_risk = fields.minimum_risk.map(RiskLevel::as_str);
    let priority = fields.priority.as_str();
    query!(
        "UPDATE tasks
         SET title = ?1, description = ?2, ticket = ?3, is_part_of_ticket = ?4,
             minimum_risk = ?5, priority = ?6, repository_id = ?7
         WHERE id = ?8",
        fields.title,
        fields.description,
        fields.ticket,
        fields.is_part_of_ticket,
        minimum_risk,
        priority,
        repository,
        task.0
    )
    .execute(connection)
    .await?;
    Ok(())
}

async fn delete_dependency(
    connection: &mut SqliteConnection,
    task: TaskId,
    dependency: TaskId,
) -> Result<(), sqlx::Error> {
    query!(
        "DELETE FROM task_dependencies WHERE task_id = ?1 AND dependency_id = ?2",
        task.0,
        dependency.0
    )
    .execute(connection)
    .await?;
    Ok(())
}

async fn insert(
    connection: &mut SqliteConnection,
    task: &NewTask,
    origin: &Origin,
) -> Result<TaskId, sqlx::Error> {
    let kind = task.kind.as_str();
    let minimum_risk = task.minimum_risk.map(RiskLevel::as_str);
    let priority = task.priority.as_str();
    let id = query!(
        "INSERT INTO tasks
             (project_id, kind, title, description, ticket, is_part_of_ticket, minimum_risk,
              priority, repository_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        origin.project,
        kind,
        task.title,
        task.description,
        task.ticket,
        task.is_part_of_ticket,
        minimum_risk,
        priority,
        origin.repository
    )
    .execute(&mut *connection)
    .await?
    .last_insert_rowid();
    Ok(TaskId(id))
}

pub async fn end_as_cancelled(
    connection: &mut SqliteConnection,
    task: TaskId,
    reason: Option<&str>,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let at = at.as_millisecond();
    query!(
        "UPDATE tasks SET cancelled_at_ms = ?1, cancel_reason = ?2 WHERE id = ?3",
        at,
        reason,
        task.0
    )
    .execute(connection)
    .await?;
    Ok(())
}

async fn insert_dependency(
    connection: &mut SqliteConnection,
    task: TaskId,
    dependency: TaskId,
) -> Result<(), sqlx::Error> {
    query!(
        "INSERT INTO task_dependencies (task_id, dependency_id) VALUES (?1, ?2)",
        task.0,
        dependency.0
    )
    .execute(connection)
    .await?;
    Ok(())
}

pub async fn is_in_project(
    connection: &mut SqliteConnection,
    id: TaskId,
    project: i64,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM tasks WHERE id = ?1 AND project_id = ?2)
               AS "exists!: bool""#,
        id.0,
        project
    )
    .fetch_one(connection)
    .await
}

pub async fn has_task(executor: impl SqliteExecutor<'_>, id: TaskId) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM tasks WHERE id = ?1) AS "exists!: bool""#,
        id.0
    )
    .fetch_one(executor)
    .await
}

pub async fn summaries(
    connection: &mut SqliteConnection,
    silence: &Silence<'_>,
    project: Option<i64>,
    task_and_its_dependencies: Option<TaskId>,
) -> Result<Vec<TaskSummary>, sqlx::Error> {
    let task = task_and_its_dependencies.map(|id| id.0);
    let rows = query!(
        r#"SELECT tasks.id AS "id!", projects.name AS project, tasks.kind,
               repositories.name AS "repository?", tasks.title,
               tasks.ticket, tasks.is_part_of_ticket AS "is_part_of_ticket: bool",
               tasks.minimum_risk, tasks.priority,
               tasks.completed_at_ms IS NOT NULL AS "is_complete!: bool",
               tasks.cancelled_at_ms IS NOT NULL AS "is_cancelled!: bool",
               COALESCE(tasks.completed_at_ms, tasks.cancelled_at_ms) AS "ended_at_ms?: i64",
               EXISTS (SELECT 1 FROM claims
                       WHERE claims.task_id = tasks.id AND claims.lost_as = 'rejected')
                   AS "is_rejected!: bool",
               (SELECT json_group_array(dependency_id ORDER BY dependency_id)
                FROM task_dependencies WHERE task_id = tasks.id) AS "depends_on!: Json<Vec<i64>>",
               EXISTS (SELECT 1 FROM task_dependencies
                       JOIN tasks AS dependencies ON dependencies.id = dependency_id
                       WHERE task_id = tasks.id AND dependencies.completed_at_ms IS NULL)
                   AS "has_incomplete_dependency!: bool",
               (SELECT json_group_array(dependency_id ORDER BY dependency_id)
                FROM task_dependencies JOIN tasks AS dependencies ON dependencies.id = dependency_id
                WHERE task_id = tasks.id AND dependencies.cancelled_at_ms IS NOT NULL)
                   AS "cancelled_dependencies!: Json<Vec<i64>>",
               workers.name AS "holder?", workers.id AS "holder_id?",
               claims.id AS "claim_id?",
               workers.last_check_in_at_ms,
               (SELECT min(stuck_reasons.id) FROM stuck_reasons
                WHERE claim_id = claims.id AND stuck_reasons.ended_at_ms IS NULL)
                   AS "stuck?: i64"
           FROM tasks JOIN projects ON projects.id = tasks.project_id
               LEFT JOIN repositories ON repositories.id = tasks.repository_id
               LEFT JOIN claims ON claims.task_id = tasks.id AND claims.ended_at_ms IS NULL
               LEFT JOIN workers ON workers.id = claims.worker_id
           WHERE (?1 IS NULL OR tasks.project_id = ?1)
               AND (?2 IS NULL OR tasks.id = ?2 OR tasks.id IN
                   (SELECT dependency_id FROM task_dependencies WHERE task_id = ?2))
           ORDER BY tasks.id"#,
        project,
        task
    )
    .fetch_all(&mut *connection)
    .await?;
    let mut pull_requests = pull_requests_of(connection, project, task).await?;
    let mut tasks = Vec::with_capacity(rows.len());
    for row in rows {
        let kind = row.kind.parse().map_err(undecodable)?;
        let holder = row.claim_id.zip(row.holder.zip(row.holder_id));
        let claim = match holder {
            None => None,
            Some((claim, (worker, id))) => {
                let is_silent = silence.is_silent(id);
                let claim = claim_of(connection, claim, kind, worker, is_silent).await?;
                let last_check_in = row.last_check_in_at_ms;
                claim.map(|claim| Claim {
                    is_stuck: row.stuck.is_some(),
                    held_up: HeldUp {
                        stuck: row.stuck,
                        silent_since_ms: last_check_in.filter(|_| claim.is_worker_silent),
                    },
                    ..claim
                })
            }
        };
        let progress = claim.as_ref().map(|claim| &claim.progress);
        let end = if row.is_complete {
            Some(TaskEnd::Complete)
        } else {
            row.is_cancelled.then_some(TaskEnd::Cancelled)
        };
        tasks.push(TaskSummary {
            id: TaskId(row.id),
            pull_requests: pull_requests.remove(&row.id).unwrap_or_default(),
            project: row.project,
            kind,
            repository: row.repository,
            title: row.title,
            ticket: row.ticket,
            is_part_of_ticket: row.is_part_of_ticket,
            minimum_risk: row
                .minimum_risk
                .map(|level| level.parse().map_err(undecodable))
                .transpose()?,
            priority: row.priority.parse().map_err(undecodable)?,
            depends_on: row.depends_on.0.into_iter().map(TaskId).collect(),
            is_rejected: row.is_rejected,
            ended_at: time_of(row.ended_at_ms)?,
            state: TaskState::of(end, progress, row.has_incomplete_dependency),
            claim,
            cancelled_dependencies: row
                .cancelled_dependencies
                .0
                .into_iter()
                .map(TaskId)
                .collect(),
        });
    }
    Ok(tasks)
}

async fn claim_of(
    connection: &mut SqliteConnection,
    claim: i64,
    kind: TaskKind,
    worker: String,
    is_silent: bool,
) -> Result<Option<Claim>, sqlx::Error> {
    let progress = marked_progress_of(connection, claim, kind).await?;
    let Some((progress, marks)) = progress else {
        return Ok(None);
    };
    Ok(Some(Claim {
        id: ClaimId(claim),
        worker,
        is_worker_silent: !progress.waits_for_review() && is_silent,
        progress,
        marks,
        causes: causes_waited_for(connection, claim).await?,
        is_stuck: false,
        held_up: HeldUp::default(),
        sent_back: sent_back(connection, claim).await?,
        approved: approved(connection, claim).await?,
        was_approval_dropped: was_approval_dropped(connection, claim).await?,
    }))
}

pub fn time_of(at_ms: Option<i64>) -> Result<Option<Timestamp>, sqlx::Error> {
    let at = at_ms.map(Timestamp::from_millisecond).transpose();
    at.map_err(|error| sqlx::Error::Decode(error.into()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use brig_domain::GitHubRepository;
    use brig_proto::host::{self, AddTasksRequest};
    use tempfile::TempDir;

    use super::*;
    use crate::DependenciesNotInLine;
    use crate::checkout::Checkout;
    use crate::silence::Listening;
    use crate::{Clock, Paths};

    async fn store_with_a_project() -> (TempDir, Store) {
        let directory = tempfile::tempdir().unwrap();
        let paths = Paths::under(directory.path());
        fs::create_dir(paths.data_directory()).unwrap();
        let store = Store::open(&paths).await.unwrap();
        let web = "web".parse().unwrap();
        store
            .create_project(&web, Timestamp::UNIX_EPOCH, Door::Socket)
            .await
            .unwrap();
        (directory, store)
    }

    async fn add(store: &Store, depends_on: &[i64]) -> i64 {
        let request = AddTasksRequest {
            tasks: vec![host::NewTask {
                project: "web".into(),
                kind: host::TaskKind::Report.into(),
                title: "Look".into(),
                ticket: Some("ENG-1".into()),
                depends_on: depends_on.into(),
                ..Default::default()
            }],
        };
        let tasks = request.try_into().unwrap();
        let added = store.add_tasks(&tasks, Timestamp::UNIX_EPOCH, Door::Socket);
        added.await.unwrap().0.ids[0].0
    }

    async fn states(store: &Store) -> Vec<TaskState> {
        let tasks = store
            .tasks(
                &TaskFilter::default(),
                &Listening::start(&Clock::system()).silence(),
            )
            .await
            .unwrap();
        tasks.into_iter().map(|task| task.state).collect()
    }

    #[tokio::test]
    async fn a_task_is_blocked_until_every_dependency_is_complete() {
        use TaskState::{Blocked, Complete, Ready};
        let (_directory, store) = store_with_a_project().await;
        let first = add(&store, &[]).await;
        let second = add(&store, &[]).await;
        let third = add(&store, &[second, first]).await;
        add(&store, &[third]).await;
        assert_eq!(states(&store).await, [Ready, Ready, Blocked, Blocked]);
        for (id, expected) in [
            (first, [Complete, Ready, Blocked, Blocked]),
            (second, [Complete, Complete, Ready, Blocked]),
        ] {
            sqlx::query("UPDATE tasks SET completed_at_ms = 1 WHERE id = ?1")
                .bind(id)
                .execute(store.pool())
                .await
                .unwrap();
            assert_eq!(states(&store).await, expected);
        }
        let third = store
            .task(TaskId(third), &Listening::start(&Clock::system()).silence())
            .await
            .unwrap();
        assert_eq!(third.summary.state, Ready);
        assert_eq!(third.summary.depends_on, [TaskId(first), TaskId(second)]);
        let dependencies = third
            .dependencies
            .iter()
            .map(|dependency| (dependency.task.id.0, dependency.task.state));
        assert_eq!(
            dependencies.collect::<Vec<_>>(),
            [(first, Complete), (second, Complete)]
        );
    }

    async fn store_with_a_repository() -> (TempDir, Store) {
        let (directory, store) = store_with_a_project().await;
        register_brig(&store).await;
        (directory, store)
    }

    async fn register_brig(store: &Store) {
        let repository = host::AddRepositoryRequest {
            name: "brig".into(),
            path: "/srv/checkout".into(),
            ..Default::default()
        };
        let checkout = Checkout {
            path: "/srv/checkout".into(),
            github: Some(GitHubRepository {
                owner: "ada".into(),
                name: "brig".into(),
            }),
        };
        let repository = repository.try_into().unwrap();
        store
            .add_repository(&repository, &checkout, Timestamp::UNIX_EPOCH, Door::Socket)
            .await
            .unwrap();
    }

    async fn add_pull_requests(
        store: &Store,
        count: usize,
        depends_on: impl Fn(usize) -> Vec<usize>,
    ) -> AddedTasks {
        let tasks = (0..count).map(|number| host::NewTask {
            key: Some(format!("t{number}")),
            project: "web".into(),
            repository: Some("brig".into()),
            kind: host::TaskKind::PullRequest.into(),
            title: "Look".into(),
            ticket: Some("ENG-1".into()),
            depends_on_keys: depends_on(number)
                .into_iter()
                .map(|dependency| format!("t{dependency}"))
                .collect(),
            ..Default::default()
        });
        let tasks = AddTasksRequest {
            tasks: tasks.collect(),
        };
        let tasks = tasks.try_into().unwrap();
        let added = store.add_tasks(&tasks, Timestamp::UNIX_EPOCH, Door::Socket);
        added.await.unwrap().0
    }

    #[tokio::test]
    async fn dependencies_on_many_branches_are_told_apart() {
        let (_directory, store) = store_with_a_repository().await;
        let added = add_pull_requests(&store, 200, |number| match number {
            0 | 100 => vec![],
            198 => vec![99, 197],
            199 => vec![0, 50, 99],
            _ => vec![number - 1],
        })
        .await;
        let expected = DependenciesNotInLine {
            task: added.ids[198],
            repository: "brig".into(),
            dependencies: vec![added.ids[99], added.ids[197]],
        };
        assert_eq!(added.not_in_line, [expected]);
    }

    #[tokio::test]
    async fn a_repository_is_told_apart_from_a_removed_one_that_had_its_name() {
        let (_directory, store) = store_with_a_repository().await;
        let old = add_pull_requests(&store, 1, |_| vec![]).await.ids[0];
        sqlx::query("UPDATE tasks SET completed_at_ms = 1")
            .execute(store.pool())
            .await
            .unwrap();
        let brig = "brig".parse().unwrap();
        store
            .remove_repository(&brig, Timestamp::UNIX_EPOCH, Door::Socket)
            .await
            .unwrap();
        register_brig(&store).await;
        let new = add_pull_requests(&store, 1, |_| vec![]).await.ids[0];
        let task = [TaskId(add(&store, &[old.0, new.0]).await)];
        let mut connection = store.pool().acquire().await.unwrap();
        let dependencies = PullRequestDependencies::read(&mut connection, &task);
        assert_eq!(dependencies.await.unwrap().not_in_line(), []);
    }
}
