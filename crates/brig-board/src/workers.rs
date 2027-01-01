use brig_coordinator::{Coordinator, PaneStanding, StoreError, Update, Worker, WorkerStanding};
use brig_domain::TaskId;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, connected, link_attrs};
use topcoat::view::{View, component, emit, live};

use crate::address::{Address, WORKERS};
use crate::session::{SignedInUpdates, coordinator};
use crate::status::whole_minutes;

pub const fn pane_in_words(pane: PaneStanding) -> &'static str {
    match pane {
        PaneStanding::NotKnownYet => "pane not known yet",
        PaneStanding::NoPane => "no pane",
        PaneStanding::PaneOpen => "pane open",
        PaneStanding::Looping => "pane open, looping",
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Holder {
    pub pane: PaneStanding,
    pub port_taken: Option<u16>,
    pub silent: Option<String>,
}

impl Holder {
    pub async fn of(coordinator: &Coordinator, task: TaskId) -> Result<Option<Self>, StoreError> {
        let workers = coordinator.workers().await?;
        let mut workers = workers.into_iter();
        let holder = workers.find(|worker| worker.task == Some(task));
        Ok(holder.map(|worker| Self {
            pane: worker.pane,
            port_taken: port_taken(&worker),
            silent: silent(&worker),
        }))
    }
}

pub const fn port_taken(worker: &Worker) -> Option<u16> {
    match worker.standing {
        WorkerStanding::PortTaken(port) => Some(port),
        WorkerStanding::Pending | WorkerStanding::Live | WorkerStanding::Removed => None,
    }
}

fn silent(worker: &Worker) -> Option<String> {
    worker.is_silent.then(|| match worker.quiet_for {
        Some(quiet_for) => format!("last checked in {} ago", whole_minutes(quiet_for)),
        None => "has never checked in".into(),
    })
}

#[derive(Debug, PartialEq, Eq)]
struct Row {
    name: String,
    does: Does,
    port_taken: Option<u16>,
    pane: Option<PaneStanding>,
    silent: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Does {
    Words(&'static str),
    Holds(TaskId),
    Idle(String),
}

impl Row {
    fn of(worker: Worker) -> Self {
        let does = match (worker.standing, worker.task, worker.idle_for) {
            (WorkerStanding::Pending, ..) => Does::Words("unfinished"),
            (WorkerStanding::Removed, ..) => Does::Words("being removed"),
            (_, Some(task), _) => Does::Holds(task),
            (_, None, Some(idle_for)) => Does::Idle(whole_minutes(idle_for)),
            (_, None, None) => Does::Words("idle"),
        };
        let can_have_a_pane = !matches!(does, Does::Words(_));
        Self {
            does,
            port_taken: port_taken(&worker),
            pane: can_have_a_pane.then_some(worker.pane),
            silent: silent(&worker),
            name: worker.name,
        }
    }
}

const fn changes_a_worker(update: Update) -> bool {
    match update {
        Update::Task(_) | Update::Workers | Update::Panes | Update::Silence | Update::Status => {
            true
        }
        Update::Project
        | Update::Repositories
        | Update::BoardSessions
        | Update::Refusals
        | Update::Leftovers => false,
    }
}

async fn read(cx: &Cx, updates: &SignedInUpdates<'_>) -> Result<Vec<Row>> {
    let coordinator = coordinator(cx);
    let workers = updates.read(|| coordinator.workers()).await?;
    let rows = workers.into_iter().map(Row::of);
    Ok(rows.collect())
}

#[component]
pub async fn workers(cx: &Cx, address: Address) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        let mut shown = read(cx, &updates).await?;
        loop {
            let token = emit! {
                <section id="workers" aria-labelledby=(WORKERS)>
                    <h2 id=(WORKERS) tabindex="-1">"Workers"</h2>
                    if shown.is_empty() {
                        <p class="dim">
                            "There are no Workers yet. "
                            <code>"brig worker add"</code>
                            " makes one."
                        </p>
                    } else {
                        <ul>
                            for row in &shown {
                                <li id=(format!("worker-{}", row.name))>
                                    <strong>(&row.name)</strong>
                                    match &row.does {
                                        Does::Words(words) => <span>(*words)</span>,
                                        Does::Idle(time) => <span>"idle for " (time)</span>,
                                        Does::Holds(task) => {
                                            <a
                                                id=(format!("held-{task}"))
                                                (link_attrs(
                                                    cx,
                                                    address.picking(*task),
                                                    PrefetchMode::Never,
                                                ))
                                            >
                                                "holds #"
                                                (task.to_string())
                                            </a>
                                        },
                                    }
                                    if let Some(pane) = row.pane {
                                        <span class="dim">(pane_in_words(pane))</span>
                                    }
                                    if let Some(port) = row.port_taken {
                                        <span class="trouble">"port " (port.to_string()) " taken"</span>
                                    }
                                    if let Some(silent) = &row.silent {
                                        <span class="trouble">"silent, " (silent)</span>
                                    }
                                </li>
                            }
                        </ul>
                    }
                </section>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(changes_a_worker).await?;
                let now = read(cx, &updates).await?;
                if now != shown {
                    shown = now;
                    break;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn worker(standing: WorkerStanding) -> Worker {
        Worker {
            name: "ada".into(),
            repository_name: None,
            brig_worker_version: "0.1.0".into(),
            kit_hash: "c0ffee".into(),
            kits: None,
            standing,
            last_check_in_at: None,
            quiet_for: None,
            is_listening: false,
            pane: PaneStanding::NoPane,
            port: 24_801,
            task: None,
            is_silent: false,
            idle_for: Some(Duration::from_secs(150)),
        }
    }

    fn row(does: Does) -> Row {
        Row {
            name: "ada".into(),
            does,
            port_taken: None,
            pane: Some(PaneStanding::NoPane),
            silent: None,
        }
    }

    #[test]
    fn a_worker_says_what_it_does_and_whether_a_pane_is_open() {
        let idle = || row(Does::Idle("2m".into()));
        let live = worker(WorkerStanding::Live);
        assert_eq!(Row::of(live.clone()), idle());
        for pane in [
            PaneStanding::NotKnownYet,
            PaneStanding::PaneOpen,
            PaneStanding::Looping,
        ] {
            let worker = Worker {
                pane,
                ..live.clone()
            };
            let pane = Some(pane);
            assert_eq!(Row::of(worker), Row { pane, ..idle() });
        }
        let taken = Row {
            port_taken: Some(24_801),
            ..idle()
        };
        let port = WorkerStanding::PortTaken(24_801);
        assert_eq!(Row::of(worker(port)), taken);
        for (standing, words) in [
            (WorkerStanding::Pending, "unfinished"),
            (WorkerStanding::Removed, "being removed"),
        ] {
            let pane = None;
            let expected = row(Does::Words(words));
            let expected = Row { pane, ..expected };
            assert_eq!(Row::of(worker(standing)), expected);
        }
    }

    #[test]
    fn a_silent_worker_says_when_it_last_checked_in() {
        let silent = |quiet_for| {
            let worker = Worker {
                task: Some(TaskId(7)),
                is_silent: true,
                idle_for: None,
                quiet_for,
                ..worker(WorkerStanding::Live)
            };
            Row::of(worker)
        };
        for (quiet_for, words) in [
            (None, "has never checked in"),
            (Some(Duration::from_secs(1_019)), "last checked in 16m ago"),
        ] {
            let expected = Row {
                silent: Some(words.into()),
                ..row(Does::Holds(TaskId(7)))
            };
            assert_eq!(silent(quiet_for), expected);
        }
    }
}
