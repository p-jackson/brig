use brig_coordinator::{Leftover, Update};
use brig_domain::with_hidden_shown;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, connected, link_attrs};
use topcoat::view::{View, component, emit, live, view};

use crate::address::Address;
use crate::follow_ups::{MOST_DRAWN, more_than};
use crate::panel::time;
use crate::session::{SignedInUpdates, coordinator};

#[derive(PartialEq)]
struct Shown {
    all: usize,
    drawn: Vec<Leftover>,
}

async fn read(cx: &Cx, updates: &SignedInUpdates<'_>) -> Result<Shown> {
    let coordinator = coordinator(cx);
    let mut drawn = updates.read(|| coordinator.leftovers()).await?;
    let all = drawn.len();
    drawn.truncate(MOST_DRAWN);
    Ok(Shown { all, drawn })
}

const fn changes_a_leftover(update: Update) -> bool {
    matches!(update, Update::Task(_) | Update::Leftovers)
}

fn how_many(count: usize) -> String {
    match count {
        0 => "There are no Leftovers".into(),
        1 => "1 Leftover".into(),
        count => format!("{count} Leftovers"),
    }
}

#[component]
pub async fn leftovers(cx: &Cx, address: Address) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        let mut shown = read(cx, &updates).await?;
        loop {
            let token = emit! {
                <section class="project" id="leftovers">
                    <h2 tabindex="-1">(how_many(shown.all))</h2>
                    <p class="hint">
                        "Brig keeps something of an ended Task here when deleting it could lose \
                         work. It stays until you delete it."
                    </p>
                    if !shown.drawn.is_empty() {
                        <ol class="leftovers">
                            for leftover in &shown.drawn {
                                kept(leftover: leftover, address: &address)
                            }
                        </ol>
                    }
                    if let Some(more) = more_than(shown.all, &shown.drawn) {
                        <p class="hint" id="more-leftovers">
                            (more)
                            " They come up here as you delete the ones above. "
                            <code>"brig leftover list"</code>
                            " lists every one."
                        </p>
                    }
                </section>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(changes_a_leftover).await?;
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
async fn kept(cx: &Cx, leftover: &Leftover, address: &Address) -> Result<impl View> {
    let Leftover {
        id,
        task,
        title,
        kept_at,
        path,
        commit,
    } = leftover;
    let path = with_hidden_shown(&path.display().to_string());
    Ok(view! {
        <li id=(format!("leftover-{id}"))>
            <p class="about">
                <strong>
                    if commit.is_some() {
                        "A prototype commit"
                    } else {
                        "A review worktree"
                    }
                </strong>
                " of "
                <a (link_attrs(cx, address.picking(*task), PrefetchMode::Never))>
                    "Task "
                    (task.to_string())
                    ": "
                    (title)
                </a>
            </p>
            if let Some(commit) = commit {
                <p>"Commit " <code>(commit.to_string())</code> " in the checkout " <code>(&path)</code></p>
            } else {
                <p><code>(&path)</code></p>
            }
            <p class="dim">
                "Leftover "
                (id.to_string())
                ", kept at "
                time(at: *kept_at)
                if commit.is_some() {
                    ". Its Worker handed it in with the report."
                } else {
                    ". You edited it, or git could not say whether you did."
                }
            </p>
            if commit.is_some() {
                command(
                    id: format!("review-{id}"),
                    words: format!("brig review {task}"),
                    does: "lays it out for you to read.",
                )
                command(
                    id: format!("delete-{id}"),
                    words: format!("brig leftover delete {id}"),
                    does: "deletes the commit.",
                )
            } else {
                command(
                    id: format!("delete-{id}"),
                    words: format!("brig leftover delete {id}"),
                    does: "deletes the worktree, with everything you changed in it.",
                )
            }
        </li>
    })
}

#[component]
pub async fn command(cx: &Cx, id: String, words: String, does: &'static str) -> Result<impl View> {
    Ok(view! {
        <p class="command">
            <code id=(&id)>(&words)</code>
            " "
            <button type="button" data-copies=(&id)>
                "Copy"
                <span class="unseen">" " (&words)</span>
            </button>
            " "
            (does)
        </p>
    })
}
