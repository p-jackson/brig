use brig_coordinator::{Claim, PaneStanding, PastClaim, StuckEnd, StuckReason, Task};
use brig_domain::with_hidden_shown;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{View, ViewExt, component, view};

use crate::address::{Act, Address};
use crate::panel::time;
use crate::release::{offer, open, shown};
use crate::workers::Holder;

fn is_open(claim: Option<&Claim>, reason: &StuckReason) -> bool {
    reason.ended_at.is_none() && claim.is_some_and(|claim| claim.id == reason.claim)
}

fn question(task: &Task) -> Option<usize> {
    let claim = task.summary.claim.as_ref();
    let mut reasons = task.stuck_reasons.iter();
    reasons.rposition(|reason| is_open(claim, reason))
}

pub const fn held_up_by(claim: &Claim) -> Option<&'static str> {
    match (claim.is_stuck, claim.is_worker_silent) {
        (true, true) => Some("is stuck and silent"),
        (true, false) => Some("is stuck"),
        (false, true) => Some("is silent"),
        (false, false) => None,
    }
}

#[component]
pub async fn held_up(
    cx: &Cx,
    task: &Task,
    holder: Option<&Holder>,
    named: Option<&PastClaim>,
    address: &Address,
) -> Result<impl View> {
    let claim = task.summary.claim.as_ref();
    let held_up = claim.and_then(|claim| Some((claim, held_up_by(claim)?)));
    let question = question(task).and_then(|at| Some((at, task.stuck_reasons.get(at)?)));
    let opened = match address.act {
        Some(Act::Release(shown)) => named.map(|named| (shown, named)),
        _ => None,
    };
    let silent = holder.and_then(|holder| holder.silent.as_deref());
    Ok(view! {
        if held_up.is_some() || opened.is_some() {
            <section class="decision" id="held-up" aria-label="What holds the Worker up">
                if let Some((claim, words)) = held_up {
                    <h3>"Worker " (&claim.worker) " " (words)</h3>
                    if let Some((at, reason)) = question {
                        said(reason: reason, at: at, is_over: None)
                    }
                    if let Some(silent) = silent {
                        <p>
                            "It "
                            (silent)
                            " and still holds this Task. One command that takes long looks the same."
                        </p>
                    }
                    if let Some(holder) = holder {
                        where_to_answer(
                            worker: &claim.worker,
                            is_stuck: claim.is_stuck,
                            holder: holder,
                        )
                    }
                    if opened.is_none() {
                        offer(task: task.summary.id, claim: shown(claim), address: address)
                    }
                }
                if let Some((claim, named)) = opened {
                    open(task: task, claim: claim, named: named, address: address)
                }
            </section>
        }
    }
    .boxed())
}

#[component]
async fn where_to_answer(
    cx: &Cx,
    worker: &str,
    is_stuck: bool,
    holder: &Holder,
) -> Result<impl View> {
    let is_offered = matches!(
        holder.pane,
        PaneStanding::NoPane | PaneStanding::NotKnownYet
    );
    Ok(view! {
        <p>
            if is_stuck {
                "Answer it in herdr, in the pane of "
                <strong>(worker)</strong>
                ". It carries on by itself."
            } else {
                "See what it does in herdr, in the pane of "
                <strong>(worker)</strong>
                "."
            }
            match holder.pane {
                PaneStanding::PaneOpen => " That pane is open.",
                PaneStanding::Looping => " That pane is open, and loops.",
                PaneStanding::NoPane => " No pane is open on it. This opens one:",
                PaneStanding::NotKnownYet => {
                    " The Coordinator has just started, so it is not known yet whether one is \
                     open. This opens one, unless there is one:"
                },
            }
        </p>
        if is_offered {
            <p class="command">
                <code id="open-command">"brig worker open " (worker)</code>
                " "
                <button type="button" data-copies="open-command">"Copy"</button>
            </p>
        }
        if let Some(port) = holder.port_taken {
            <p class="trouble">
                "Another program has port "
                (port.to_string())
                ", which is this Worker's, so the Worker cannot reach the Coordinator."
            </p>
        }
    })
}

const fn ended_by_in_words(end: Option<StuckEnd>) -> &'static str {
    match end {
        Some(StuckEnd::Worker) => ". It carried on at ",
        Some(StuckEnd::Approval) => {
            ". It stopped counting as stuck when you approved the Task, at "
        }
        Some(StuckEnd::SendBack) => {
            ". It stopped counting as stuck when you sent the Task back, at "
        }
        None => ". It stopped counting as stuck at ",
    }
}

#[component]
async fn said(
    cx: &Cx,
    reason: &StuckReason,
    at: usize,
    is_over: Option<bool>,
) -> Result<impl View> {
    Ok(view! {
        <figure class="said" id=(format!("stuck-{at}"))>
            <figcaption class="dim">
                if reason.is_before_start {
                    "From the Sandbox of Worker "
                    (&reason.worker)
                    ", before it started on the Task, at "
                } else {
                    "Worker "
                    (&reason.worker)
                    " wrote at "
                }
                time(at: reason.at)
                match (is_over, reason.ended_at) {
                    (None, _) => {},
                    (Some(_), Some(ended_at)) => {
                        (ended_by_in_words(reason.ended_by))
                        time(at: ended_at)
                    },
                    (Some(true), None) => ". It had not carried on when its Claim ended",
                    (Some(false), None) => ". It has not carried on since",
                }
                if reason.is_before_start {
                    ". "
                    <code>"brig-worker"</code>
                    " writes a reason itself when the reset before a Task fails. Brig cannot tell \
                     that from what the Worker writes"
                }
                "."
            </figcaption>
            <blockquote
                class="written"
                data-untrusted=""
                tabindex="0"
                aria-label=(format!("Written in the Sandbox of Worker {}", reason.worker))
            >
                <bdi>(with_hidden_shown(reason.text.trim()))</bdi>
            </blockquote>
        </figure>
    })
}

#[component]
pub async fn other_reasons(cx: &Cx, task: &Task) -> Result<impl View> {
    let claim = task.summary.claim.as_ref();
    let question = question(task);
    let others = task.stuck_reasons.iter().enumerate();
    let others = others.filter(|&(at, _)| Some(at) != question);
    let others: Vec<_> = others.rev().collect();
    let heading = if question.is_some() {
        "Stuck before"
    } else {
        "Stuck reasons"
    };
    Ok(view! {
        if !others.is_empty() {
            <h3>(heading)</h3>
            <ul class="related" id="stuck-reasons">
                for (at, reason) in others {
                    <li>said(reason: reason, at: at, is_over: Some(!is_open(claim, reason)))</li>
                }
            </ul>
        }
    })
}
