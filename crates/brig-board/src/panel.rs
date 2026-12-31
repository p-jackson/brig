use brig_coordinator::{Coordinator, Door, HostSideChange, ReadError, Task, TaskSummary, Unknown};
use brig_domain::{HistoryFilter, TaskFilter, TaskId, TaskState};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, connected, link_attrs};
use topcoat::view::{View, component, emit, live, view};

use crate::address::{Address, filter_id, fold_id, row_id};
use crate::all_tasks::changes_a_task;
use crate::history::entry_of;
use crate::session::{SignedInUpdates, coordinator};
use crate::standing::Standing;

struct Overview {
    task: Task,
    standing: Standing,
    dependencies: Vec<Related>,
    holds_up: Vec<Related>,
    history: Vec<HostSideChange>,
    place_in_list: Option<String>,
}

struct Related {
    id: TaskId,
    title: String,
    standing: String,
}

async fn read(cx: &Cx, address: &Address, picked: TaskId) -> Result<Option<Overview>, ReadError> {
    match overview(cx, address, picked).await {
        Err(ReadError::Unknown(Unknown::Task(_))) => Ok(None),
        overview => overview.map(Some),
    }
}

async fn overview(cx: &Cx, address: &Address, picked: TaskId) -> Result<Overview, ReadError> {
    let coordinator = coordinator(cx);
    let task = coordinator.task(picked).await?;
    let of_this_task = HistoryFilter {
        task: Some(picked),
        ..HistoryFilter::default()
    };
    let history = coordinator.history(&of_this_task).await?;
    let all = coordinator.tasks(&TaskFilter::default()).await?;
    let is_complete = |id| {
        let mut all = all.iter();
        all.any(|task| task.id == id && task.state == TaskState::Complete)
    };
    let related = |task: &TaskSummary| Related {
        id: task.id,
        title: task.title.clone(),
        standing: Standing::of(task, is_complete).in_full(),
    };
    let is_held_up =
        |task: &&TaskSummary| task.state == TaskState::Blocked && task.depends_on.contains(&picked);
    let holds_up = if task.summary.state == TaskState::Complete {
        Vec::new()
    } else {
        all.iter().filter(is_held_up).map(related).collect()
    };
    let dependencies = task.dependencies.iter();
    Ok(Overview {
        standing: Standing::of(&task.summary, is_complete),
        dependencies: dependencies.map(|on| related(&on.task)).collect(),
        holds_up,
        history,
        place_in_list: place_in_list(coordinator, address, &all, &task.summary),
        task,
    })
}

fn place_in_list(
    coordinator: &Coordinator,
    address: &Address,
    all: &[TaskSummary],
    task: &TaskSummary,
) -> Option<String> {
    if !address.filter.admits(task) {
        return None;
    }
    let oldest = all.iter().find(|other| other.project == task.project)?.id;
    if coordinator.is_folded(task) && !address.unfolded.contains(&oldest) {
        Some(fold_id(oldest))
    } else {
        Some(row_id(task.id))
    }
}

#[component]
pub async fn panel(cx: &Cx, address: Address) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        loop {
            let overview = match address.picked {
                Some(picked) => updates.read(|| read(cx, &address, picked)).await?,
                None => None,
            };
            let token = emit! {
                match (&overview, address.picked) {
                    (Some(overview), Some(_)) => {
                        close(address: &address, place: overview.place_in_list.as_deref())
                        overview_of(overview: overview, address: &address)
                    },
                    (None, Some(picked)) => {
                        close(address: &address, place: None)
                        <p class="hint">"There is no Task " (picked.to_string()) "."</p>
                    },
                    _ => <p class="hint">"Pick a Task to see it here."</p>,
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            updates.wait_for(changes_a_task).await?;
        }
    })
}

#[component]
async fn close(cx: &Cx, address: &Address, place: Option<&str>) -> Result<impl View> {
    let filter = filter_id(address.filter);
    let link = address.closing(place.unwrap_or(&filter));
    Ok(view! {
        <a
            class="close"
            (link_attrs(cx, link, PrefetchMode::Never))
        >
            "Close"
        </a>
    })
}

#[component]
async fn overview_of(cx: &Cx, overview: &Overview, address: &Address) -> Result<impl View> {
    let Overview {
        task,
        standing,
        dependencies,
        holds_up,
        history,
        place_in_list: _,
    } = overview;
    let summary = &task.summary;
    Ok(view! {
        <p class="dim">
            "Task "
            (summary.id.to_string())
            " in "
            (&summary.project)
        </p>
        <h2 id="picked">(&summary.title)</h2>
        <dl class="fields">
            <dt>"State"</dt>
            <dd data-tone=(standing.tone)>(standing.in_full())</dd>
            if let Some(claim) = &summary.claim {
                <dt>"Held by"</dt>
                <dd>(&claim.worker)</dd>
            }
            if let Some(ended_at) = summary.ended_at {
                <dt>"Ended"</dt>
                <dd>time(at: ended_at)</dd>
            }
            if let Some(reason) = &task.cancel_reason {
                <dt>"Reason"</dt>
                <dd class="written">(reason.trim_end())</dd>
            }
            <dt>"Kind"</dt>
            <dd>(summary.kind.as_str())</dd>
            if let Some(repository) = &summary.repository {
                <dt>"Repository"</dt>
                <dd>(repository)</dd>
            }
            <dt>"Priority"</dt>
            <dd>(summary.priority.as_str())</dd>
            if let Some(level) = summary.minimum_risk {
                <dt>"Minimum Risk Level"</dt>
                <dd>(level.as_str())</dd>
            }
            if let Some(ticket) = &summary.ticket {
                <dt>"Ticket"</dt>
                <dd>
                    if summary.is_part_of_ticket {
                        "part of "
                    }
                    (ticket)
                </dd>
            }
        </dl>
        if let Some(description) = &task.description {
            <h3>"Description"</h3>
            <p class="written">(description.trim_end())</p>
        }
        related(id: "depends-on", heading: "Depends on", tasks: dependencies, address: address)
        related(id: "holds-up", heading: "Holds up", tasks: holds_up, address: address)
        <h3>"History"</h3>
        <ol class="history">
            for HostSideChange { at, door, change } in history {
                if let Some(entry) = entry_of(change.clone()) {
                    <li>
                        <p class="dim">time(at: *at) " " (through(*door))</p>
                        <p class="written">(&entry.words)</p>
                        if !entry.edits.is_empty() {
                            <dl>
                                for edit in &entry.edits {
                                    <dt>(edit.field)</dt>
                                    <dd class="written">
                                        <del>
                                            <span class="unseen">"before: "</span>
                                            (edit.before.trim_end())
                                        </del>
                                    </dd>
                                    <dd class="written">
                                        <ins>
                                            <span class="unseen">"after: "</span>
                                            (edit.after.trim_end())
                                        </ins>
                                    </dd>
                                }
                            </dl>
                        }
                    </li>
                }
            }
        </ol>
    })
}

#[component]
async fn related(
    cx: &Cx,
    id: &str,
    heading: &str,
    tasks: &[Related],
    address: &Address,
) -> Result<impl View> {
    Ok(view! {
        if !tasks.is_empty() {
            <h3>(heading)</h3>
            <ul class="related" id=(id)>
                for task in tasks {
                    <li>
                        <a (link_attrs(cx, address.picking(task.id), PrefetchMode::Never))>
                            "#"
                            (task.id.to_string())
                            " "
                            (&task.title)
                        </a>
                        " "
                        <span class="dim">(&task.standing)</span>
                    </li>
                }
            </ul>
        }
    })
}

#[component]
async fn time(cx: &Cx, at: Timestamp) -> Result<impl View> {
    let here = at.to_zoned_datetime(TimeZone::system());
    Ok(view! {
        <time datetime=(at.to_string())>
            (here.strftime("%Y-%m-%d %H:%M:%S").to_string())
        </time>
    })
}

const fn through(door: Door) -> &'static str {
    match door {
        Door::Board => "on the board",
        Door::Socket => "through the socket",
    }
}
