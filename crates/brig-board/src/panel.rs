use brig_coordinator::{
    Coordinator, Door, HostSideChange, PastClaim, ReadError, Task, TaskSummary, Unknown, Update,
};
use brig_domain::{AttachmentId, HistoryFilter, TaskFilter, TaskId, TaskState};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, connected, link_attrs};
use topcoat::view::{View, ViewExt, component, emit, live, view};

use crate::address::{Act, Address, View as BoardView, counts_id, filter_id, fold_id, row_id};
use crate::attachments::{Document, Listed, Texts, document, list_of_attachments, no_attachment};
use crate::changes::table_of_changes;
use crate::covered::short_commit;
use crate::decisions::{DROPPED, decided, decision};
use crate::history::{FieldEdit, TICKET, entry_of};
use crate::links::{pull_request_or_requests, pull_requests, ticket, urls_of};
use crate::release::{released, with_nothing_shown};
use crate::results::Moves;
use crate::session::{SignedInUpdates, coordinator};
use crate::standing::{Standing, is_held_up_by};
use crate::stuck::{held_up, other_reasons};
use crate::verdict::why_it_came;
use crate::workers::{Holder, pane_in_words};

#[derive(PartialEq)]
enum Shown {
    Nothing,
    NoTask(TaskId),
    NoAttachment(TaskId, AttachmentId, Option<String>),
    Overview(Box<Overview>),
    Document(Box<Document>),
}

#[derive(PartialEq)]
struct Overview {
    task: Task,
    attachments: Vec<Listed>,
    moves: Moves,
    standing: Standing,
    holder: Option<Holder>,
    named: Option<PastClaim>,
    dependencies: Vec<Related>,
    holds_up: Vec<Related>,
    history: Vec<HostSideChange>,
    place_in_list: Option<String>,
}

#[derive(PartialEq)]
struct Related {
    id: TaskId,
    title: String,
    standing: String,
}

fn changes_the_panel(update: Update) -> bool {
    !matches!(
        update,
        Update::BoardSessions | Update::Repositories | Update::Refusals | Update::Leftovers
    )
}

async fn read(
    cx: &Cx,
    updates: &SignedInUpdates<'_>,
    address: &Address,
    texts: &mut Texts,
) -> Result<Shown> {
    let Some(picked) = address.picked else {
        return Ok(Shown::Nothing);
    };
    let Some(opened) = address.opened else {
        let Some(mut overview) = updates.read(|| read_overview(cx, address, picked)).await? else {
            return Ok(Shown::NoTask(picked));
        };
        texts.read_openings(cx, updates, picked).await?;
        overview.attachments = texts.listed(&overview.task, &overview.moves);
        return Ok(Shown::Overview(Box::new(overview)));
    };
    let read = updates.read(|| read_task(cx, address, picked)).await?;
    let Some((task, moves, place_in_list)) = read else {
        return Ok(Shown::NoTask(picked));
    };
    let Some(document) = Document::of(task, &moves, opened, place_in_list.clone()) else {
        return Ok(Shown::NoAttachment(picked, opened, place_in_list));
    };
    texts.read_document(cx, updates, opened).await?;
    Ok(Shown::Document(Box::new(document)))
}

fn unless_unknown<T>(read: Result<T, ReadError>) -> Result<Option<T>, ReadError> {
    match read {
        Err(ReadError::Unknown(Unknown::Task(_))) => Ok(None),
        read => read.map(Some),
    }
}

async fn read_task(
    cx: &Cx,
    address: &Address,
    picked: TaskId,
) -> Result<Option<(Task, Moves, Option<String>)>, ReadError> {
    let coordinator = coordinator(cx);
    let Some(task) = unless_unknown(coordinator.task(picked).await)? else {
        return Ok(None);
    };
    let moves = coordinator.moves_of_attachments(picked).await?;
    let all = coordinator.tasks(&TaskFilter::default()).await?;
    let place = place_in_list(coordinator, address, &all, &task.summary);
    Ok(Some((task, moves, place)))
}

async fn read_overview(
    cx: &Cx,
    address: &Address,
    picked: TaskId,
) -> Result<Option<Overview>, ReadError> {
    unless_unknown(overview(cx, address, picked).await)
}

async fn overview(cx: &Cx, address: &Address, picked: TaskId) -> Result<Overview, ReadError> {
    let coordinator = coordinator(cx);
    let task = coordinator.task(picked).await?;
    let holder = Holder::of(coordinator, picked).await?;
    let named = match address.act {
        Some(Act::Release(shown)) => coordinator.claim(picked, shown).await?,
        Some(Act::Released(claim)) => {
            let shown = with_nothing_shown(claim);
            coordinator.claim(picked, shown).await?
        }
        _ => None,
    };
    let moves = coordinator.moves_of_attachments(picked).await?;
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
    let is_held_up = |task: &&TaskSummary| is_held_up_by(task, picked);
    let holds_up = if task.summary.state == TaskState::Complete {
        Vec::new()
    } else {
        all.iter().filter(is_held_up).map(related).collect()
    };
    let dependencies = task.dependencies.iter();
    Ok(Overview {
        standing: Standing::of(&task.summary, is_complete),
        dependencies: dependencies.map(|on| related(&on.task)).collect(),
        holder,
        named,
        holds_up,
        history,
        attachments: Vec::new(),
        moves,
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
    if address.view == BoardView::FollowUps {
        return None;
    }
    if address.view == BoardView::InProgress {
        let is_shown = task.claim.is_some();
        return Some(if is_shown {
            row_id(task.id)
        } else {
            counts_id(oldest)
        });
    }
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
        let mut texts = Texts::default();
        let mut shown = read(cx, &updates, &address, &mut texts).await?;
        loop {
            let token = emit! {
                match &shown {
                    Shown::Overview(overview) => {
                        close(address: &address, place: overview.place_in_list.as_deref())
                        overview_of(overview: overview, address: &address)
                    },
                    Shown::Document(shown) => {
                        document(
                            document: shown,
                            html: texts.document(),
                            is_as_written: texts.is_as_written(),
                            address: &address,
                        )
                    },
                    Shown::NoTask(picked) => {
                        close(address: &address, place: None)
                        <p class="hint">"There is no Task " (picked.to_string()) "."</p>
                    },
                    Shown::NoAttachment(picked, opened, place) => {
                        no_attachment(
                            task: *picked,
                            attachment: *opened,
                            place_in_list: place.as_deref(),
                            address: &address,
                        )
                    },
                    Shown::Nothing => <p class="hint">"Pick a Task to see it here."</p>,
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(changes_the_panel).await?;
                let now = read(cx, &updates, &address, &mut texts).await?;
                if now != shown {
                    shown = now;
                    break;
                }
            }
        }
    })
}

#[component]
pub async fn close(cx: &Cx, address: &Address, place: Option<&str>) -> Result<impl View> {
    let elsewhere = match address.view {
        BoardView::InProgress | BoardView::FollowUps | BoardView::Refusals => {
            address.view.id().to_owned()
        }
        BoardView::AllTasks => filter_id(address.filter),
    };
    let link = address.closing(place.unwrap_or(&elsewhere));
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
        holder,
        named,
        dependencies,
        holds_up,
        history,
        attachments,
        moves,
        place_in_list: _,
    } = overview;
    let summary = &task.summary;
    let state = standing.in_full();
    Ok(view! {
        <p class="dim">
            "Task "
            (summary.id.to_string())
            " in "
            (&summary.project)
        </p>
        <h2 id="picked">(&summary.title)</h2>
        decided(task: task, history: history, address: address)
        released(named: named.as_ref(), address: address)
        held_up(
            task: task,
            holder: holder.as_ref(),
            named: named.as_ref(),
            address: address,
        )
        decision(task: task, history: history, standing: &state, address: address)
        why_it_came(task: task, address: address)
        table_of_changes(task: task, moves: moves, address: address)
        fields(task: task, standing: standing, holder: holder.as_ref())
        other_reasons(task: task)
        if let Some(description) = &task.description {
            <h3>"Description"</h3>
            <p class="written">(description.trim_end())</p>
        }
        list_of_attachments(attachments: attachments, address: address)
        related(id: "depends-on", heading: "Depends on", tasks: dependencies, address: address)
        related(id: "holds-up", heading: "Holds up", tasks: holds_up, address: address)
        <h3>"History"</h3>
        <ol class="history">
            for (number, made) in history.iter().enumerate() {
                let HostSideChange { at, door, change, dropped_at } = made;
                if let Some(entry) = entry_of(change.clone()) {
                    <li>
                        <p class="dim">time(at: *at) " " (through(*door))</p>
                        <p class="written">(&entry.words)</p>
                        if !entry.commits.is_empty() {
                            <ul class="covered" aria-label="Commits it covers">
                                for covered in &entry.commits {
                                    <li>
                                        <code>(covered.change.as_str())</code>
                                        " at "
                                        <code title=(covered.commit.as_str())>
                                            (short_commit(covered.commit.as_str()))
                                        </code>
                                    </li>
                                }
                            </ul>
                        }
                        if let Some(dropped_at) = dropped_at {
                            <p>(DROPPED) ". Dropped at " time(at: *dropped_at) "."</p>
                        }
                        if !entry.edits.is_empty() {
                            edits_made(edits: &entry.edits, entry: number)
                        }
                    </li>
                }
            }
        </ol>
    }
    .boxed())
}

#[component]
async fn edits_made(cx: &Cx, edits: &[FieldEdit], entry: usize) -> Result<impl View> {
    Ok(view! {
        <dl>
            for edit in edits {
                <dt>(edit.field)</dt>
                <dd class="written">
                    <del>
                        <span class="unseen">"before: "</span>
                        value(edit: edit, text: &edit.before, id: format!("ticket-before-{entry}"))
                    </del>
                </dd>
                <dd class="written">
                    <ins>
                        <span class="unseen">"after: "</span>
                        value(edit: edit, text: &edit.after, id: format!("ticket-after-{entry}"))
                    </ins>
                </dd>
            }
        </dl>
    })
}

#[component]
async fn value(cx: &Cx, edit: &FieldEdit, text: &str, id: String) -> Result<impl View> {
    Ok(view! {
        if edit.field == TICKET {
            ticket(identifier: text, id: id)
        } else {
            (text.trim_end())
        }
    })
}

#[component]
async fn fields(
    cx: &Cx,
    task: &Task,
    standing: &Standing,
    holder: Option<&Holder>,
) -> Result<impl View> {
    let summary = &task.summary;
    let urls = urls_of(&summary.pull_requests);
    Ok(view! {
        <dl class="fields">
            <dt>"State"</dt>
            <dd data-tone=(standing.tone)>(standing.in_full())</dd>
            if let Some(claim) = &summary.claim {
                <dt>"Held by"</dt>
                <dd id="holder">
                    (&claim.worker)
                    if let Some(holder) = holder {
                        ", "
                        (pane_in_words(holder.pane))
                    }
                </dd>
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
            if let Some(identifier) = &summary.ticket {
                <dt>"Ticket"</dt>
                <dd>
                    if summary.is_part_of_ticket {
                        "part of "
                    }
                    ticket(identifier: identifier, id: "picked-ticket".into())
                </dd>
            }
            if !urls.is_empty() {
                <dt>(pull_request_or_requests(urls.len()))</dt>
                <dd>
                    pull_requests(
                        urls: &urls,
                        id: "picked-pull-request".into(),
                    )
                </dd>
            }
        </dl>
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
pub async fn time(cx: &Cx, at: Timestamp) -> Result<impl View> {
    Ok(view! {
        <time datetime=(at.to_string())>(in_local_time(at))</time>
    })
}

pub fn in_local_time(at: Timestamp) -> String {
    let here = at.to_zoned_datetime(TimeZone::system());
    here.strftime("%Y-%m-%d %H:%M:%S").to_string()
}

pub const fn through(door: Door) -> &'static str {
    match door {
        Door::Board => "on the board",
        Door::Socket => "through the socket",
    }
}
