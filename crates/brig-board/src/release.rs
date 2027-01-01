use brig_coordinator::{
    ChangeError, Claim, ClaimEnd, PastClaim, StuckEnd, StuckReason, Task, Unknown,
};
use brig_domain::{ClaimId, HeldUp, ShownClaim, TaskAndReason, TaskId};
use brig_proto::host::ReleaseTaskRequest;
use serde::Deserialize;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::see_other;
use topcoat::router::response::{IntoResponse, Response};
use topcoat::router::{StatusCode, route};
use topcoat::runtime::{PrefetchMode, link_attrs};
use topcoat::view::{View, component, view};

use crate::address::{Act, Address, RELEASE, RELEASED, View as BoardView, open_id, words_id};
use crate::decisions::{NOT_THIS_BOX, in_words, sends};
use crate::seal::seal_of;
use crate::session::{coordinator, logged};
use crate::stuck::held_up_by;

const LOSES: &str = "Unpushed work is lost";

#[derive(Deserialize)]
struct Sent {
    task: i64,
    claim: String,
    seal: Option<String>,
    text: String,
    at: String,
}

#[route(POST "/release")]
async fn release(cx: &Cx, Form(sent): Form<Sent>) -> Result<Response> {
    let task = TaskId(sent.task);
    let Ok(claim) = sent.claim.parse::<ShownClaim>() else {
        return StatusCode::BAD_REQUEST.into_response(cx);
    };
    let address = Address::from_link(&sent.at);
    let mut address = address.unwrap_or(Address::of(BoardView::InProgress));
    address.picked = Some(task);
    if sent.seal != Some(seal_of(cx, RELEASE, task, claim)) {
        return (StatusCode::CONFLICT, NOT_THIS_BOX).into_response(cx);
    }
    let text = sent.text.replace("\r\n", "\n");
    let request = ReleaseTaskRequest {
        id: sent.task,
        reason: Some(text).filter(|text| !text.trim().is_empty()),
    };
    let release = match TaskAndReason::try_from(request) {
        Ok(release) => release,
        Err(malformed) => {
            return (StatusCode::BAD_REQUEST, in_words(&malformed)).into_response(cx);
        }
    };
    match coordinator(cx).release_claim(&release, claim).await {
        Ok(()) => see_other(address.released(claim.id)).into_response(cx),
        Err(
            ChangeError::TaskNotClaimed { .. }
            | ChangeError::NotTheCurrentClaim { .. }
            | ChangeError::NoLongerHeldUp { .. }
            | ChangeError::Unknown(Unknown::Task(_)),
        ) => see_other(address.releasing(task, claim)).into_response(cx),
        Err(error) => Ok(logged(Err(error))?),
    }
}

pub const fn shown(claim: &Claim) -> ShownClaim {
    ShownClaim {
        id: claim.id,
        held_up: claim.held_up,
    }
}

pub fn with_nothing_shown(id: ClaimId) -> ShownClaim {
    ShownClaim {
        id,
        held_up: HeldUp::default(),
    }
}

fn what_is_over(opened: HeldUp, named: &PastClaim, reasons: &[StuckReason]) -> String {
    let worker = &named.worker;
    let since = "since you opened this box";
    let Some(stuck) = opened.stuck else {
        return if named.has_checked_in {
            format!("{worker} has checked in {since}")
        } else {
            format!(
                "{worker} has not checked in {since}, but it is not known yet whether it is still \
                 silent: the machine slept or the Coordinator started again, so {worker} is given \
                 its time to check in once more"
            )
        };
    };
    let reason = reasons.iter().find(|reason| reason.id == stuck);
    match reason.and_then(|reason| reason.ended_by) {
        Some(StuckEnd::Worker) => format!("{worker} has carried on {since}"),
        Some(StuckEnd::Approval) => format!(
            "You approved this Task {since}, and {worker} has not counted as stuck from then on"
        ),
        Some(StuckEnd::SendBack) => format!(
            "You sent this Task back {since}, and {worker} has not counted as stuck from then on"
        ),
        None => format!("{worker} does not count as stuck any more"),
    }
}

fn what_ended_it(named: &PastClaim, newer: Option<&str>) -> String {
    let worker = &named.worker;
    let why = match named.lost_as {
        Some(ClaimEnd::Released) => format!("This Task was released from {worker} already."),
        Some(ClaimEnd::Cancelled) => "This Task was cancelled.".into(),
        Some(ClaimEnd::Rejected) => "This Task was rejected.".into(),
        None => format!("{worker} completed this Task."),
    };
    match newer {
        None => why,
        Some(newer) => format!(
            "{why} {newer} holds it now, under a new Claim, which this box does not release."
        ),
    }
}

fn why_not(opened: ShownClaim, named: &PastClaim, task: &Task) -> Option<String> {
    let current = task.summary.claim.as_ref();
    let Some(current) = current.filter(|current| current.id == opened.id) else {
        return Some(what_ended_it(named, current.map(|newer| &*newer.worker)));
    };
    if opened.held_up.still_stands(current.held_up) {
        return None;
    }
    let over = what_is_over(opened.held_up, named, &task.stuck_reasons);
    let now = held_up_by(current).map_or_else(String::new, |now| {
        format!(
            " {} {now} now, which this box was not opened for.",
            named.worker
        )
    });
    Some(format!("{over}. Nothing was released.{now}"))
}

fn box_name(task: TaskId, claim: ShownClaim) -> String {
    format!("{RELEASE}-{task} for Claim {claim}")
}

#[component]
pub async fn offer(
    cx: &Cx,
    task: TaskId,
    claim: ShownClaim,
    address: &Address,
) -> Result<impl View> {
    let link = address.releasing(task, claim);
    Ok(view! {
        <p class="choice">
            <a
                class="button"
                id=(open_id(RELEASE))
                data-opens=(box_name(task, claim))
                (link_attrs(cx, link, PrefetchMode::Never))
            >
                "Release\u{2026} "
                <span class="warning">(LOSES)</span>
                <span class="kept" hidden="">" What you wrote is kept"</span>
            </a>
        </p>
    })
}

#[component]
pub async fn open(
    cx: &Cx,
    task: &Task,
    claim: ShownClaim,
    named: &PastClaim,
    address: &Address,
) -> Result<impl View> {
    let id = task.summary.id;
    let current = task.summary.claim.as_ref();
    let why = why_not(claim, named, task);
    let is_current = why.is_none();
    let newer = current.filter(|claim| !is_current && !claim.held_up.is_nothing());
    let newer = newer.map(shown);
    let is_approved = is_current && current.is_some_and(|claim| claim.approved.is_some());
    let words = words_id(RELEASE, id);
    let changed = format!("{words}-changed");
    Ok(view! {
        <form
            method="post"
            action="/release"
            id=(format!("{RELEASE}-{id}"))
            data-box=(box_name(id, claim))
        >
            <input type="hidden" name="seal" value=(seal_of(cx, RELEASE, id, claim))>
            <input type="hidden" name="task" value=(id.to_string())>
            <input type="hidden" name="claim" value=(claim.to_string())>
            <input type="hidden" name="at" value=(address.at_the_panel())>
            <div class="changed" id=(&changed) role="alert">
                if let Some(why) = &why {
                    <p>(why)</p>
                }
            </div>
            if is_current {
                <p class="unopened" id=(format!("{words}-unopened"))>
                    "You did not open this box by a press in this page, or you left it with the \
                     browser's own Back or Forward. Nothing can be sent from it. Press Back \
                     below and open it again."
                </p>
                <p>
                    "This takes the Task back from Worker "
                    (&named.worker)
                    ". The Task can be claimed again, and starts from scratch. Work that was not \
                     pushed is lost, and this cannot be undone."
                    if is_approved {
                        " Your approval goes with it."
                    }
                </p>
            }
            <label for=(&words)>"Why? You may leave this empty."</label>
            <textarea id=(&words) name="text" rows="3" aria-describedby=(&changed)></textarea>
            <p class="choice">
                sends(
                    name: "Release the Task",
                    is_current: is_current,
                    short: is_current.then(|| LOSES.to_owned()),
                )
                " "
                if let Some(newer) = newer {
                    <a
                        class="button"
                        id=(format!("{words}-newer"))
                        data-opens=(box_name(id, newer))
                        (link_attrs(cx, address.releasing(id, newer), PrefetchMode::Never))
                    >
                        "Release as it stands now\u{2026} "
                        <span class="warning">(LOSES)</span>
                    </a>
                    " "
                }
                <a
                    class="button"
                    id=(format!("{words}-back"))
                    (link_attrs(cx, address.putting_off(RELEASE), PrefetchMode::Never))
                >
                    "Back"
                </a>
            </p>
        </form>
    })
}

#[component]
pub async fn released(cx: &Cx, named: Option<&PastClaim>, address: &Address) -> Result<impl View> {
    let is_told = matches!(address.act, Some(Act::Released(_)));
    let named = named.filter(|named| is_told && named.lost_as == Some(ClaimEnd::Released));
    Ok(view! {
        if let Some(PastClaim { worker, .. }) = named {
            <p class="notice" id=(RELEASED) role="status" tabindex="-1">
                <strong>"Released from " (worker)</strong>
                ". The Task starts from scratch with the next Worker that claims it, which may be "
                (worker)
                " again. A Session that still works on it is told to stop at its next check-in."
            </p>
        }
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use brig_coordinator::{Change, Door, HostSideChange};
    use brig_domain::HistoryFilter;
    use jiff::Timestamp;
    use topcoat::router::{Method, header};

    use super::*;
    use crate::server::tests::{Answer, Pages, on_pages};

    const UNTIL_SILENT: Duration = Duration::from_mins(15);

    struct Held {
        pages: Pages,
        ada: i64,
        task: i64,
    }

    impl Held {
        async fn by_ada(pages: Pages) -> Self {
            pages.create("web").await;
            let task = pages.add("web", "One", &[]).await;
            let ada = pages.worker("ada").await;
            pages.confirm("ada").await;
            let held = Self { pages, ada, task };
            held.claims().await;
            held
        }

        async fn claims(&self) {
            let claimed = self.pages.coordinator.next_task(self.ada).await;
            claimed.unwrap().unwrap();
        }

        async fn claim(&self) -> ShownClaim {
            let task = self.pages.coordinator.task(TaskId(self.task)).await;
            shown(&task.unwrap().summary.claim.unwrap())
        }

        async fn release(&self, claim: ShownClaim, rest: &str) -> Answer {
            let task = self.task;
            let seal = self.pages.seal(RELEASE, task, claim);
            let body = format!("task={task}&claim={claim}&seal={seal}&{rest}");
            self.pages.post("/release", &body).await
        }

        async fn releases(&self) -> Vec<HostSideChange> {
            let everything = HistoryFilter::default();
            let mut history = self.pages.coordinator.history(&everything).await.unwrap();
            history.retain(|entry| matches!(entry.change, Change::TaskReleased { .. }));
            history
        }
    }

    fn assert_leads_to(answer: &Answer, to: &str) {
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
        assert_eq!(answer.header(header::LOCATION), Some(to));
    }

    #[tokio::test]
    async fn a_silent_workers_task_is_released_with_the_reason_that_was_given() {
        for (text, reason) in [("It+is%0D%0Agone", Some("It is\ngone")), ("+", None)] {
            on_pages(async |pages| {
                let held = Held::by_ada(pages).await;
                held.pages.time.pass(UNTIL_SILENT);
                let (task, claim) = (held.task, held.claim().await);
                let page = held.pages.read(&format!("/in-progress?task={task}")).await;
                assert!(page.contains("Worker ada is silent"), "{page}");
                assert!(page.contains(LOSES), "{page}");
                assert!(!page.contains("action=\"/release\""), "{page}");
                let answer = held.release(claim, &format!("text={text}&at=/tasks")).await;
                let to = format!("/tasks?task={task}&released={}#released", claim.id);
                assert_leads_to(&answer, &to);
                let [released] = &held.releases().await[..] else {
                    panic!("there is one release");
                };
                assert_eq!(released.door, Door::Board);
                let expected = Change::TaskReleased {
                    task_id: task,
                    worker: "ada".into(),
                    reason: reason.map(Into::into),
                };
                assert_eq!(released.change, expected);
                let page = held.pages.read(&to).await;
                assert!(
                    page.contains("<strong>Released from ada</strong>"),
                    "{page}"
                );

                let again = held.release(claim, "text=&at=").await;
                let to = format!("/in-progress?task={task}&release={claim}#release-{task}-text");
                assert_leads_to(&again, &to);
                assert_eq!(held.releases().await.len(), 1);
            })
            .await;
        }
    }

    #[tokio::test]
    async fn a_task_is_not_released_while_its_worker_carries_on_or_under_another_claim() {
        on_pages(async |pages| {
            let held = Held::by_ada(pages).await;
            let (task, claim) = (held.task, held.claim().await);
            let box_of =
                |claim| format!("/in-progress?task={task}&release={claim}#release-{task}-text");
            assert_leads_to(&held.release(claim, "text=&at=").await, &box_of(claim));
            held.pages.time.pass(UNTIL_SILENT);
            assert_leads_to(&held.release(claim, "text=&at=").await, &box_of(claim));
            let claim = held.claim().await;
            held.release(claim, "text=&at=").await;
            held.claims().await;
            held.pages.time.pass(UNTIL_SILENT);
            assert_leads_to(&held.release(claim, "text=&at=").await, &box_of(claim));
            assert_ne!(held.claim().await.id, claim.id);
            assert_eq!(held.releases().await.len(), 1);
        })
        .await;
    }

    #[tokio::test]
    async fn a_release_needs_its_own_seal_and_a_reason_of_a_reasons_length() {
        on_pages(async |pages| {
            let held = Held::by_ada(pages).await;
            held.pages.time.pass(UNTIL_SILENT);
            let (task, claim) = (held.task, held.claim().await);
            let pages = &held.pages;
            for seal in [
                String::new(),
                pages.seal("reject", task, claim),
                pages.seal(RELEASE, task + 1, claim),
                pages.seal(RELEASE, task, claim.id),
                pages.seal(RELEASE, task, with_nothing_shown(claim.id)),
            ] {
                let body = format!("task={task}&claim={claim}&seal={seal}&text=&at=");
                let answer = pages.post("/release", &body).await;
                assert_eq!(answer.status, StatusCode::CONFLICT);
                assert_eq!(answer.body, NOT_THIS_BOX);
            }
            let long = format!("text={}&at=", "a".repeat(2_001));
            let answer = held.release(claim, &long).await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST);
            assert_eq!(answer.body, "The reason is too long. Nothing was sent.");
            for body in [
                "",
                "task=1&text=&at=",
                "task=1&claim=one&text=&at=",
                "task=1&claim=1&text=&at=",
                "task=1&claim=1..&at=",
            ] {
                let answer = pages.post("/release", body).await;
                assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{body}");
            }
            assert_eq!(held.releases().await, []);
        })
        .await;
    }

    #[tokio::test]
    async fn no_address_opens_the_box_or_says_that_something_was_released() {
        on_pages(async |pages| {
            let held = Held::by_ada(pages).await;
            held.pages.time.pass(UNTIL_SILENT);
            let (task, claim) = (held.task, held.claim().await);
            for query in [
                format!("release={claim}"),
                format!("release={}", with_nothing_shown(ClaimId(99))),
                "released=99".into(),
            ] {
                let link = format!("/in-progress?task={task}&{query}");
                let answer = held.pages.ask(Method::GET, &link).await;
                assert_leads_to(&answer, &format!("/in-progress?task={task}#panel"));
            }
            let link = format!("/in-progress?task={task}&released={}", claim.id);
            let page = held.pages.read(&link).await;
            assert!(!page.contains("Released from"), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn a_silence_that_a_sleep_hides_is_not_taken_for_a_sign_of_life() {
        on_pages(async |pages| {
            let held = Held::by_ada(pages).await;
            held.pages.time.pass(UNTIL_SILENT);
            let opened = held.claim().await;
            let link = format!("/in-progress?task={}&release={opened}", held.task);
            let page = held.pages.read_in_use(&link).await;
            assert!(page.contains("data-sends"), "{page}");

            held.pages.time.sleep(UNTIL_SILENT);
            let page = held.pages.read_in_use(&link).await;
            assert!(page.contains("ada has not checked in since"), "{page}");
            assert!(
                page.contains("not known yet whether it is still silent"),
                "{page}"
            );
            assert!(!page.contains("data-sends"), "{page}");

            held.pages.time.pass(UNTIL_SILENT);
            let page = held.pages.read_in_use(&link).await;
            assert!(page.contains("data-sends"), "{page}");

            held.claims().await;
            let page = held.pages.read_in_use(&link).await;
            assert!(page.contains("ada has checked in since"), "{page}");
            assert!(!page.contains("-newer"), "{page}");

            held.pages.time.pass(UNTIL_SILENT);
            let page = held.pages.read_in_use(&link).await;
            assert!(page.contains("ada is silent now, which this box"), "{page}");
            assert!(page.contains("-newer"), "{page}");
            assert!(!page.contains("data-sends"), "{page}");
        })
        .await;
    }

    #[test]
    fn a_box_says_what_ended_the_claim_it_was_opened_for() {
        let named = |lost_as| PastClaim {
            worker: "ada".into(),
            lost_as,
            has_checked_in: false,
        };
        let why = |lost_as, newer: Option<&str>| what_ended_it(&named(lost_as), newer);
        for (lost_as, newer, expected) in [
            (
                Some(ClaimEnd::Released),
                None,
                "This Task was released from ada already.",
            ),
            (Some(ClaimEnd::Cancelled), None, "This Task was cancelled."),
            (Some(ClaimEnd::Rejected), None, "This Task was rejected."),
            (None, None, "ada completed this Task."),
            (
                Some(ClaimEnd::Released),
                Some("grace"),
                "This Task was released from ada already. grace holds it now, under a new Claim, \
                 which this box does not release.",
            ),
        ] {
            assert_eq!(why(lost_as, newer), expected);
        }
    }

    #[test]
    fn a_box_names_what_ended_being_stuck() {
        let named = PastClaim {
            worker: "ada".into(),
            lost_as: None,
            has_checked_in: true,
        };
        let opened = HeldUp {
            stuck: Some(7),
            silent_since_ms: None,
        };
        for (ended_by, expected) in [
            (
                Some(StuckEnd::Worker),
                "ada has carried on since you opened this box",
            ),
            (
                Some(StuckEnd::Approval),
                "You approved this Task since you opened this box, and ada has not counted as \
                 stuck from then on",
            ),
            (
                Some(StuckEnd::SendBack),
                "You sent this Task back since you opened this box, and ada has not counted as \
                 stuck from then on",
            ),
            (None, "ada does not count as stuck any more"),
        ] {
            let reason = StuckReason {
                id: 7,
                claim: ClaimId(3),
                worker: "ada".into(),
                at: Timestamp::UNIX_EPOCH,
                text: "Which key?".into(),
                ended_at: Some(Timestamp::UNIX_EPOCH),
                ended_by,
                is_before_start: false,
            };
            assert_eq!(what_is_over(opened, &named, &[reason]), expected);
        }
    }
}
