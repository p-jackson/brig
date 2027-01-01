use brig_coordinator::{Update, Worker};
use brig_domain::TaskFilter;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, connected, link_attrs};
use topcoat::view::{View, component, emit, live, view};

use crate::address::{Address, Filter, filter_id};
use crate::session::{SignedInUpdates, coordinator};

const MOST_IN_A_TAB: usize = 99;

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
                    if shown.free.is_empty() {
                        <span class="dim">"No Worker is free"</span>
                    } else {
                        <a
                            class="dim"
                            (link_attrs(cx, Address::of_the_workers(), PrefetchMode::Never))
                        >
                            "Free: "
                            (shown.free.join(", "))
                        </a>
                    }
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

#[component]
pub async fn count_in_a_tab(
    cx: &Cx,
    id: &'static str,
    count: usize,
    is_to_be_seen: bool,
) -> Result<impl View> {
    Ok(view! {
        <span class=(if is_to_be_seen { "count to-be-seen" } else { "count" }) id=(id)>
            if let Some(short) = cut(count) {
                <span aria-hidden="true">(short)</span>
                <span class="unseen">(count.to_string())</span>
            } else {
                (count.to_string())
            }
        </span>
    })
}

fn cut(count: usize) -> Option<String> {
    (count > MOST_IN_A_TAB).then(|| format!("{MOST_IN_A_TAB}+"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_of_three_digits_is_cut() {
        assert_eq!(cut(99), None);
        for count in [100, 12_345] {
            assert_eq!(cut(count).as_deref(), Some("99+"));
        }
    }
}
