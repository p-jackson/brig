use brig_coordinator::{Update, Worker};
use brig_domain::TaskFilter;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, connected, link_attrs};
use topcoat::view::{View, component, emit, live};

use crate::address::{Address, Filter, filter_id};
use crate::session::{SignedInUpdates, coordinator};

#[derive(PartialEq)]
struct Counts {
    waiting: usize,
    free: Vec<String>,
}

const fn changes_a_count(update: Update) -> bool {
    matches!(update, Update::Task(_) | Update::Workers)
}

async fn read(cx: &Cx, updates: &SignedInUpdates<'_>) -> Result<Counts> {
    let coordinator = coordinator(cx);
    let everything = TaskFilter::default();
    let tasks = updates.read(|| coordinator.tasks(&everything)).await?;
    let workers = updates.read(|| coordinator.workers()).await?;
    let waiting = |task: &&_| Filter::WaitingForYou.admits(task);
    let free = workers.into_iter().filter(Worker::is_free);
    Ok(Counts {
        waiting: tasks.iter().filter(waiting).count(),
        free: free.map(|worker| worker.name).collect(),
    })
}

#[component]
pub async fn counts(cx: &Cx, address: Address) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        let mut shown = read(cx, &updates).await?;
        loop {
            let token = emit! {
                <p id="counts">
                    if shown.waiting == 0 {
                        "Nothing is waiting for you"
                    } else {
                        <a
                            (link_attrs(
                                cx,
                                address.listing(
                                    Filter::WaitingForYou,
                                    &filter_id(Filter::WaitingForYou),
                                ),
                                PrefetchMode::Never,
                            ))
                        >
                            (shown.waiting.to_string())
                            " waiting for you"
                        </a>
                    }
                    " "
                    <span class="dim">
                        if shown.free.is_empty() {
                            "No Worker is free"
                        } else {
                            "Free: "
                            (shown.free.join(", "))
                        }
                    </span>
                </p>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(changes_a_count).await?;
                let now = read(cx, &updates).await?;
                if now != shown {
                    shown = now;
                    break;
                }
            }
        }
    })
}
