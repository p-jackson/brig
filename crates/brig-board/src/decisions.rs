use std::sync::Arc;

use brig_coordinator::{
    Change, ChangeError, Coordinator, Door, HostSideChange, Task, Unknown, Verdict,
};
use brig_domain::{
    DecisionKind, Malformed, NewApproval, NewRejection, NewSendBack, TaskId, TaskState, VerdictId,
};
use brig_proto::host::{RejectRequest, SendBackRequest};
use serde::Deserialize;
use topcoat::Result;
use topcoat::context::{Cx, try_context};
use topcoat::router::content::Form;
use topcoat::router::error::see_other;
use topcoat::router::response::{IntoResponse, Response};
use topcoat::router::{StatusCode, route};
use topcoat::runtime::{PrefetchMode, SignalValues, link_attrs};
use topcoat::view::{View, component, view};

use crate::address::{Act, Address, DECIDED, View as BoardView, open_id, words_id};
use crate::covered::{Coverage, not_offered, what_it_covers};
use crate::history::entry_of;
use crate::panel::through;
use crate::release::with_nothing_shown;
use crate::seal::seal_of;
use crate::session::{coordinator, logged};
use crate::verdict::command_of_review;

const APPROVE: &str = "/approve";
const SEND_BACK: &str = "/send-back";
const REJECT: &str = "/reject";
pub const DROPPED: &str = "This approval was dropped: the Worker revised the Changes since, so it \
                           allows nothing any more";
pub const NOT_THIS_BOX: &str = "This box was not opened by a press in this page, or you have signed in \
                            to the board again since. Nothing was recorded. Reload the page and \
                            open the box again.";

pub async fn only_on_what_there_is(cx: &Cx, address: &Address) -> Result<()> {
    let (Some(task), Some(act)) = (address.picked, address.act) else {
        return Ok(());
    };
    let is_box = matches!(act, Act::Decide(..) | Act::Release(_));
    let coordinator = coordinator(cx);
    let is_there = match act {
        _ if is_box && !is_asked_for_by_a_page_in_use(cx) => false,
        Act::Decide(_, verdict) | Act::Decided(verdict) => {
            logged(coordinator.has_verdict(task, verdict).await)?
        }
        Act::Release(shown) => logged(coordinator.claim(task, shown).await)?.is_some(),
        Act::Released(claim) => {
            let shown = with_nothing_shown(claim);
            logged(coordinator.claim(task, shown).await)?.is_some()
        }
    };
    if is_there {
        Ok(())
    } else {
        Err(see_other(address.doing_nothing()).into())
    }
}

fn is_asked_for_by_a_page_in_use(cx: &Cx) -> bool {
    try_context::<SignalValues>(cx).is_some()
}

#[derive(Deserialize)]
struct Approval {
    task: i64,
    verdict: i64,
    seal: Option<String>,
    at: String,
}

#[derive(Deserialize)]
struct Sent {
    task: i64,
    verdict: i64,
    seal: Option<String>,
    text: String,
    at: String,
}

enum NotRecorded {
    Malformed(Malformed),
    Refused(ChangeError),
}

#[route(POST "/approve")]
async fn approve(cx: &Cx, Form(sent): Form<Approval>) -> Result<Response> {
    let Approval {
        task,
        verdict,
        seal,
        at,
    } = sent;
    let sent = Sent {
        task,
        verdict,
        seal,
        text: String::new(),
        at,
    };
    answer(cx, DecisionKind::Approve, sent).await
}

#[route(POST "/send-back")]
async fn send_back(cx: &Cx, Form(sent): Form<Sent>) -> Result<Response> {
    answer(cx, DecisionKind::SendBack, sent).await
}

#[route(POST "/reject")]
async fn reject(cx: &Cx, Form(sent): Form<Sent>) -> Result<Response> {
    answer(cx, DecisionKind::Reject, sent).await
}

async fn answer(cx: &Cx, kind: DecisionKind, sent: Sent) -> Result<Response> {
    let (task, verdict) = (TaskId(sent.task), VerdictId(sent.verdict));
    let address = Address::from_link(&sent.at);
    let mut address = address.unwrap_or(Address::of(BoardView::InProgress));
    address.picked = Some(task);
    if sent.seal != Some(seal_of(cx, kind.as_str(), task, verdict.0)) {
        return (StatusCode::CONFLICT, NOT_THIS_BOX).into_response(cx);
    }
    match record(coordinator(cx), kind, sent).await {
        Ok(()) => see_other(address.decided(verdict)).into_response(cx),
        Err(NotRecorded::Malformed(malformed)) => {
            (StatusCode::BAD_REQUEST, in_words(&malformed)).into_response(cx)
        }
        Err(NotRecorded::Refused(error @ ChangeError::NotBuilt { .. })) => {
            let words = format!("{error}. Nothing was recorded.");
            (StatusCode::BAD_REQUEST, words).into_response(cx)
        }
        Err(NotRecorded::Refused(
            ChangeError::TaskNotWaitingForReview { .. }
            | ChangeError::NotTheCurrentVerdict { .. }
            | ChangeError::Unknown(Unknown::Task(_)),
        )) => see_other(address.deciding(task, kind, verdict)).into_response(cx),
        Err(NotRecorded::Refused(error)) => Ok(logged(Err(error))?),
    }
}

async fn record(
    coordinator: &Arc<Coordinator>,
    kind: DecisionKind,
    sent: Sent,
) -> Result<(), NotRecorded> {
    let (id, verdict_id) = (sent.task, sent.verdict);
    let text = sent.text.replace("\r\n", "\n");
    let decided = match kind {
        DecisionKind::Approve => {
            let approval = NewApproval {
                task: TaskId(id),
                verdict: VerdictId(verdict_id),
            };
            coordinator.approve(&approval).await
        }
        DecisionKind::SendBack => {
            let request = SendBackRequest {
                id,
                verdict_id,
                text,
            };
            let sent = NewSendBack::checked(request, coordinator.attachment_bytes());
            let sent = sent.map_err(NotRecorded::Malformed)?;
            let decided = coordinator.send_back(&sent, Door::Board).await;
            decided.map(|(decided, _)| decided)
        }
        DecisionKind::Reject => {
            let request = RejectRequest {
                id,
                verdict_id,
                reason: Some(text).filter(|text| !text.trim().is_empty()),
            };
            let rejection = NewRejection::try_from(request).map_err(NotRecorded::Malformed)?;
            coordinator.reject(&rejection, Door::Board).await
        }
    };
    decided.map(drop).map_err(NotRecorded::Refused)
}

pub fn in_words(malformed: &Malformed) -> String {
    match malformed {
        Malformed::BlankText { .. } => "Say what should change. Nothing was sent.".into(),
        Malformed::TextTooLong { most, found, .. } => format!(
            "This is too long: it holds {found} bytes and may hold {most}. Nothing was sent."
        ),
        Malformed::Reason => "The reason is too long. Nothing was sent.".into(),
        other => format!("This cannot be sent: {other}. Nothing was sent."),
    }
}

pub enum Shown {
    None,
    Answered(String),
    Choice(VerdictId),
    Open {
        kind: DecisionKind,
        verdict: VerdictId,
        stands: Stands,
    },
}

pub enum Stands {
    Current,
    Newer(VerdictId, Option<String>),
    Answered(String),
    NotWaiting(String),
}

fn answer_to(history: &[HostSideChange], verdict: VerdictId) -> Option<String> {
    let mut history = history.iter().rev();
    let entry = history.find(|entry| {
        matches!(
            entry.change,
            Change::TaskApproved { verdict_id, .. }
                | Change::TaskSentBack { verdict_id, .. }
                | Change::TaskRejected { verdict_id, .. }
                if verdict_id == verdict.0
        )
    })?;
    let words = entry_of(entry.change.clone())?.words;
    let door = through(entry.door);
    Some(match entry.dropped_at {
        None => format!("{words}, {door}"),
        Some(_) => format!("{words}, {door}. {DROPPED}"),
    })
}

impl Stands {
    fn in_words(self, kind: DecisionKind, verdict: VerdictId) -> Option<String> {
        let (nothing, not_part) = match kind {
            DecisionKind::Approve => ("Nothing was approved.", ""),
            DecisionKind::SendBack | DecisionKind::Reject => (
                "Nothing of what is written here was sent.",
                " What is written here is not part of that answer unless you sent it.",
            ),
        };
        match self {
            Stands::Current => None,
            Stands::Newer(newer, answer) => {
                let sent = answer.map_or_else(
                    || nothing.to_owned(),
                    |answer| format!("{answer}.{not_part}"),
                );
                Some(format!(
                    "Verdict {newer} has come since you opened this box for Verdict {verdict}. {sent} \
                     Read Verdict {newer} before you answer it."
                ))
            }
            Stands::Answered(answer) => Some(format!(
                "Verdict {verdict} has its answer already: {answer}.{not_part}"
            )),
            Stands::NotWaiting(standing) => Some(format!(
                "This Task does not wait for you any more. Its state is now: {standing}. {nothing}"
            )),
        }
    }
}

impl Shown {
    pub fn of(task: &Task, history: &[HostSideChange], standing: &str, address: &Address) -> Self {
        let current = task.verdict.as_ref().map(|verdict| verdict.id);
        let current = current.filter(|_| task.summary.state == TaskState::WaitingForReview);
        let Some(Act::Decide(kind, verdict)) = address.act else {
            if let Some(current) = current {
                return Self::Choice(current);
            }
            let latest = task.verdict.as_ref().map(|verdict| verdict.id);
            let is_told = |of| matches!(address.act, Some(Act::Decided(told)) if told == of);
            let untold = latest.filter(|&latest| !is_told(latest));
            let answer = untold.and_then(|latest| answer_to(history, latest));
            return answer.map_or(Self::None, Self::Answered);
        };
        let cannot = |latest: &Verdict| kind == DecisionKind::Approve && latest.commits().is_err();
        if current == Some(verdict) && task.verdict.as_ref().is_some_and(cannot) {
            return Self::Choice(verdict);
        }
        let answer = answer_to(history, verdict);
        let stands = match (current, answer) {
            (Some(current), _) if current == verdict => Stands::Current,
            (Some(current), answer) => Stands::Newer(current, answer),
            (None, Some(answer)) => Stands::Answered(answer),
            (None, None) => Stands::NotWaiting(standing.into()),
        };
        Self::Open {
            kind,
            verdict,
            stands,
        }
    }
}

fn box_name(kind: DecisionKind, task: TaskId, verdict: VerdictId) -> String {
    format!("{}-{task} for Verdict {verdict}", kind.as_str())
}

struct Wording {
    action: &'static str,
    name: &'static str,
    question: Option<&'static str>,
    warning: Option<&'static str>,
}

const fn wording(kind: DecisionKind) -> Wording {
    match kind {
        DecisionKind::Approve => Wording {
            action: APPROVE,
            name: "Approve",
            question: None,
            warning: None,
        },
        DecisionKind::SendBack => Wording {
            action: SEND_BACK,
            name: "Send back",
            question: Some("What should change?"),
            warning: None,
        },
        DecisionKind::Reject => Wording {
            action: REJECT,
            name: "Reject the Task",
            question: Some("Why? You may leave this empty."),
            warning: Some("The Task is cancelled for good and its Worker is told to stop."),
        },
    }
}

#[component]
pub async fn decided(
    cx: &Cx,
    task: &Task,
    history: &[HostSideChange],
    address: &Address,
) -> Result<impl View> {
    let current = task.verdict.as_ref().map(|verdict| verdict.id);
    let made = match address.act {
        Some(Act::Decided(of)) if current == Some(of) => {
            answer_to(history, of).zip(task.verdict.as_ref())
        }
        _ => None,
    };
    Ok(view! {
        if let Some((answer, verdict)) = made {
            <p class="notice" id=(DECIDED) role="status" tabindex="-1">
                <strong>(answer)</strong>
                if verdict.approval_dropped_at.is_some() {
                    "."
                } else if verdict.was_listening == Some(true) {
                    ". A Session was listening and was told at once."
                } else if verdict.was_listening == Some(false) {
                    ". No Session was listening: one is told when it next waits or asks for work. \
                     When none is open, "
                    <code>"brig worker open " (&verdict.worker)</code>
                    " starts one."
                } else {
                    "."
                }
            </p>
        }
    })
}

#[component]
pub async fn decision(
    cx: &Cx,
    task: &Task,
    history: &[HostSideChange],
    standing: &str,
    address: &Address,
) -> Result<impl View> {
    let id = task.summary.id;
    let shown = Shown::of(task, history, standing, address);
    let is_ended = task.summary.ended_at.is_some();
    let has_a_command = task.verdict.is_some() && !is_ended;
    let is_empty = matches!(shown, Shown::None) && !has_a_command;
    let is_about_the_current = match &shown {
        Shown::Choice(_) => true,
        Shown::Open { kind, stands, .. } => {
            *kind == DecisionKind::Approve && matches!(stands, Stands::Current)
        }
        Shown::None | Shown::Answered(_) => false,
    };
    let verdict = task.verdict.as_ref().filter(|_| is_about_the_current);
    let coverage = verdict.map(|verdict| Coverage::of(task, verdict));
    Ok(view! {
        if !is_empty {
            <section class="decision" id="decision" aria-label="Your Decision">
                match shown {
                    Shown::None => {},
                    Shown::Answered(answer) => {
                        <p id="answered" tabindex="-1">(answer) "."</p>
                    },
                    Shown::Choice(verdict) => {
                        match &coverage {
                            Some(Ok(coverage)) => what_it_covers(coverage: coverage),
                            Some(Err(change)) => not_offered(change: change),
                            None => {},
                        }
                        <p class="choice">
                            if matches!(coverage, Some(Ok(_))) {
                                choose(
                                    kind: DecisionKind::Approve,
                                    words: "Approve\u{2026}",
                                    warning: coverage.as_ref().and_then(|it| it.as_ref().ok()?.warning()),
                                    task: id,
                                    verdict: verdict,
                                    address: address,
                                )
                                " "
                            }
                            choose(
                                kind: DecisionKind::SendBack,
                                words: "Send back\u{2026}",
                                warning: None,
                                task: id,
                                verdict: verdict,
                                address: address,
                            )
                            " "
                            choose(
                                kind: DecisionKind::Reject,
                                words: "Reject\u{2026}",
                                warning: None,
                                task: id,
                                verdict: verdict,
                                address: address,
                            )
                        </p>
                    },
                    Shown::Open { kind, verdict, stands } => {
                        open(
                            kind: kind,
                            task: id,
                            verdict: verdict,
                            stands: stands,
                            coverage: coverage.as_ref().and_then(|coverage| coverage.as_ref().ok()),
                            address: address,
                        )
                    },
                }
                if has_a_command {
                    command_of_review(task: id)
                }
            </section>
        }
    })
}

#[component]
async fn choose(
    cx: &Cx,
    kind: DecisionKind,
    words: &'static str,
    warning: Option<String>,
    task: TaskId,
    verdict: VerdictId,
    address: &Address,
) -> Result<impl View> {
    let link = address.deciding(task, kind, verdict);
    Ok(view! {
        <a
            class="button"
            id=(open_id(kind.as_str()))
            data-opens=(box_name(kind, task, verdict))
            (link_attrs(cx, link, PrefetchMode::Never))
        >
            (words)
            if let Some(warning) = &warning {
                " "
                <span class="warning">(warning)</span>
            }
            if kind != DecisionKind::Approve {
                <span class="kept" hidden="">" What you wrote is kept"</span>
            }
        </a>
    })
}

#[component]
pub async fn sends(
    cx: &Cx,
    name: &'static str,
    is_current: bool,
    short: Option<String>,
) -> Result<impl View> {
    Ok(view! {
        <button
            aria-disabled="true"
            type="button"
            if is_current {
                data-sends=""
            }
        >
            (name)
            if let Some(short) = &short {
                " "
                <span class="warning">(short)</span>
            }
        </button>
    })
}

#[component]
async fn open(
    cx: &Cx,
    kind: DecisionKind,
    task: TaskId,
    verdict: VerdictId,
    stands: Stands,
    coverage: Option<&Coverage<'_>>,
    address: &Address,
) -> Result<impl View> {
    let Wording {
        action,
        name,
        question,
        warning,
    } = wording(kind);
    let words = words_id(kind.as_str(), task);
    let changed = format!("{words}-changed");
    let is_needed = kind == DecisionKind::SendBack;
    let is_current = matches!(stands, Stands::Current);
    let newer = match &stands {
        Stands::Newer(newer, _) => Some(*newer),
        _ => None,
    };
    let why = stands.in_words(kind, verdict);
    let short = coverage.and_then(Coverage::warning);
    Ok(view! {
        <form
            method="post"
            action=(action)
            id=(format!("{}-{task}", kind.as_str()))
            data-box=(box_name(kind, task, verdict))
        >
            <input type="hidden" name="seal" value=(seal_of(cx, kind.as_str(), task, verdict.0))>
            <input type="hidden" name="task" value=(task.to_string())>
            <input type="hidden" name="verdict" value=(verdict.to_string())>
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
            }
            if let Some(question) = question {
                <p class="dim">"This answers Verdict " (verdict.to_string()) "."</p>
                if let Some(warning) = warning {
                    <p>(warning)</p>
                }
                <label for=(&words)>(question)</label>
                <textarea
                    id=(&words)
                    name="text"
                    rows="6"
                    aria-describedby=(&changed)
                    if is_needed {
                        required=""
                    }
                ></textarea>
            } else {
                <div class="covers" id=(&words) tabindex="-1">
                    <p class="dim">"This answers Verdict " (verdict.to_string()) "."</p>
                    if let Some(coverage) = coverage {
                        what_it_covers(coverage: coverage)
                    }
                </div>
            }
            <p class="choice">
                sends(name: name, is_current: is_current, short: short)
                " "
                if let Some(newer) = newer {
                    <a
                        class="button"
                        id=(format!("{words}-newer"))
                        data-opens=(box_name(kind, task, newer))
                        (link_attrs(
                            cx,
                            address.deciding(task, kind, newer),
                            PrefetchMode::Never,
                        ))
                    >
                        "Answer Verdict "
                        (newer.to_string())
                    </a>
                    " "
                }
                <a
                    class="button"
                    id=(format!("{words}-back"))
                    (link_attrs(cx, address.putting_off(kind.as_str()), PrefetchMode::Never))
                >
                    "Back"
                </a>
            </p>
        </form>
    })
}

#[cfg(test)]
pub mod tests {
    use brig_domain::{FollowUpFilter, HistoryFilter};
    use topcoat::router::{Method, header};

    use super::*;
    use crate::server::tests::{Answer, Pages, on_pages, on_pages_of_scenario};

    pub const FORM: &str = "application/x-www-form-urlencoded";
    const WITHOUT_TEXT: &str = "task=1&verdict=1&at=";
    const ROUTES: [(&str, &str); 3] = [
        (APPROVE, "approve"),
        (SEND_BACK, "send-back"),
        (REJECT, "reject"),
    ];

    impl Pages {
        pub async fn post(&self, path: &str, body: &str) -> Answer {
            let request = self.signed_in(Method::POST, path);
            let request = request.header(header::CONTENT_TYPE, FORM);
            self.send(request, body.to_owned()).await
        }

        async fn decide(
            &self,
            (path, kind): (&str, &str),
            named: (i64, i64),
            rest: &str,
        ) -> Answer {
            let (task, verdict) = named;
            let seal = self.seal(kind, task, verdict);
            let body = format!("task={task}&verdict={verdict}&seal={seal}&{rest}");
            self.post(path, &body).await
        }

        pub async fn count_of_changes(&self) -> usize {
            let everything = HistoryFilter::default();
            self.coordinator.history(&everything).await.unwrap().len()
        }
    }

    fn assert_refused_at_the_door(answer: &Answer) {
        assert_eq!(answer.status, StatusCode::FORBIDDEN);
        let words = "The board is at http://127.0.0.1:24700 and answers nothing else.";
        assert_eq!(answer.body, words);
    }

    #[tokio::test]
    async fn only_a_form_that_the_board_posts_changes_anything() {
        on_pages_of_scenario("follow-ups", async |pages| {
            pages.create("web").await;
            let task = pages.add("web", "One", &[]).await;
            let open = FollowUpFilter::default();
            let follow_up = pages.coordinator.follow_ups(&open).await.unwrap()[0].id;
            let box_of_a_task = format!("task={task}&verdict=1&claim=1&text=No");
            let seal = pages.seal("add", 0, follow_up);
            let form = format!("title=Two&description=Two&project=web&kind=report&seal={seal}");
            let rest =
                format!("repository=&priority=normal&is_dealt_with=true&at=/tasks?task={task}");
            let rest = format!("{rest}&rows=1.identity.1");
            let body = format!("{box_of_a_task}&follow_up={follow_up}&{form}&{rest}");
            let count = pages.count_of_changes().await;
            let not_allowed = StatusCode::METHOD_NOT_ALLOWED;
            let routes = ROUTES.map(|(path, _)| path);
            for path in routes.into_iter().chain([
                "/release",
                "/add-task",
                "/mark-follow-up",
                "/mark-refusals-seen",
            ]) {
                for method in [Method::GET, Method::HEAD, Method::PUT, Method::DELETE] {
                    let query = format!("{path}?{body}");
                    let answer = pages.ask(method, &query).await;
                    assert_eq!(answer.status, not_allowed);
                }
                for kind in ["application/json", "text/plain", "multipart/form-data", ""] {
                    let request = pages.signed_in(Method::POST, path);
                    let request = request.header(header::CONTENT_TYPE, kind);
                    let answer = pages.send(request, body.clone()).await;
                    assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{kind}");
                }
                let request = pages.request(Method::POST, path);
                let request = request.header(header::CONTENT_TYPE, FORM);
                pages.send(request, body.clone()).await.assert_signed_out();
                for origin in ["null", "http://127.0.0.1:3000", "https://brig.example"] {
                    let mut request = pages.signed_in(Method::POST, path);
                    let headers = request.headers_mut().unwrap();
                    headers.insert(header::ORIGIN, origin.parse().unwrap());
                    let request = request.header(header::CONTENT_TYPE, FORM);
                    let answer = pages.send(request, body.clone()).await;
                    assert_refused_at_the_door(&answer);
                }
                let mut request = pages.signed_in(Method::POST, path);
                request.headers_mut().unwrap().remove(header::ORIGIN);
                let request = request.header(header::CONTENT_TYPE, FORM);
                let answer = pages.send(request, body.clone()).await;
                assert_refused_at_the_door(&answer);
                for host in ["brig.example", "host.docker.internal:24700"] {
                    let mut request = pages.signed_in(Method::POST, path);
                    let headers = request.headers_mut().unwrap();
                    headers.insert(header::HOST, host.parse().unwrap());
                    let request = request.header(header::CONTENT_TYPE, FORM);
                    let answer = pages.send(request, body.clone()).await;
                    assert_refused_at_the_door(&answer);
                }
            }
            assert_eq!(pages.count_of_changes().await, count);
        })
        .await;
    }

    #[tokio::test]
    async fn what_is_not_a_decision_is_refused_in_words() {
        on_pages(async |pages| {
            let [_, back, no] = ROUTES;
            let answer = pages.decide(back, (1, 1), "text=%0D%0A+&at=").await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST);
            assert_eq!(answer.body, "Say what should change. Nothing was sent.");
            let control = pages.decide(back, (1, 1), "text=%1B&at=").await;
            assert_eq!(control.status, StatusCode::BAD_REQUEST);
            assert!(control.body.contains("control character"));
            let most = usize::try_from(pages.coordinator.attachment_bytes()).unwrap();
            let long = format!("at=&text={}", "%C3%A9".repeat(most / 2 + 1));
            let answer = pages.decide(back, (1, 1), &long).await;
            let expected = format!("holds {} bytes and may hold {most}", most + 2);
            assert!(answer.body.contains(&expected), "{}", answer.body);
            let long = format!("at=&text={}", "a".repeat(2_001));
            let answer = pages.decide(no, (1, 1), &long).await;
            assert_eq!(answer.body, "The reason is too long. Nothing was sent.");
            for body in [
                "",
                "task=1&text=No&at=",
                "verdict=1&text=No&at=",
                WITHOUT_TEXT,
                "task=1&verdict=1&text=No",
                "task=1&task=1&verdict=1&text=No&at=",
                "task=one&verdict=1&text=No&at=",
                "task=1&verdict=&text=No&at=",
            ] {
                for (path, _) in ROUTES {
                    if path == APPROVE && body == WITHOUT_TEXT {
                        continue;
                    }
                    let answer = pages.post(path, body).await;
                    assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{body}");
                }
            }
        })
        .await;
    }

    #[tokio::test]
    async fn a_verdict_that_no_task_was_given_is_neither_decided_nor_shown() {
        on_pages(async |pages| {
            pages.create("web").await;
            let task = pages.add("web", "One", &[]).await;
            let count = pages.count_of_changes().await;
            for (path, name) in ROUTES {
                for (at, view) in [
                    ("/tasks?filter=ready", "/tasks?filter=ready&"),
                    ("/in-progress?task=9", "/in-progress?"),
                    ("https://brig.example/tasks", "/in-progress?"),
                    ("//brig.example/", "/in-progress?"),
                ] {
                    let at = at.replace('&', "%26");
                    let rest = format!("text=No&at={at}");
                    let answer = pages.decide((path, name), (task, 7), &rest).await;
                    assert_eq!(answer.status, StatusCode::SEE_OTHER);
                    let to = format!("{view}task={task}&{name}=7#{name}-{task}-text");
                    assert_eq!(answer.header(header::LOCATION), Some(&*to));
                }
                for name in [name, "decided"] {
                    let link = format!("/tasks?filter=ready&task={task}&{name}=7");
                    let answer = pages.ask(Method::GET, &link).await;
                    assert_eq!(answer.status, StatusCode::SEE_OTHER);
                    let to = format!("/tasks?filter=ready&task={task}#panel");
                    assert_eq!(answer.header(header::LOCATION), Some(&*to));
                }
                let page = pages.read(&format!("/tasks?task={task}")).await;
                assert!(!page.contains("id=\"decision\""), "{page}");
                assert!(!page.contains("brig review"), "{page}");
            }
            let unknown = pages.decide(ROUTES[1], (99, 7), "text=No&at=").await;
            assert_eq!(unknown.status, StatusCode::SEE_OTHER);
            let page = pages.read("/in-progress?task=99").await;
            assert!(page.contains("There is no Task 99."), "{page}");
            assert_eq!(pages.count_of_changes().await, count);
        })
        .await;
    }

    #[tokio::test]
    async fn only_the_seal_of_this_very_box_in_this_session_lets_it_send() {
        on_pages(async |pages| {
            pages.create("web").await;
            let task = pages.add("web", "One", &[]).await;
            for (path, name) in ROUTES {
                let kind: DecisionKind = name.parse().unwrap();
                let another = match kind {
                    DecisionKind::Approve => DecisionKind::Reject,
                    DecisionKind::SendBack | DecisionKind::Reject => DecisionKind::Approve,
                };
                let good = pages.seal(kind.as_str(), task, 7);
                let seals = [
                    String::new(),
                    format!("seal={}&", pages.seal(another.as_str(), task, 7)),
                    format!("seal={}&", pages.seal(kind.as_str(), task + 1, 7)),
                    format!("seal={}&", pages.seal(kind.as_str(), task, 8)),
                    format!("seal={}&", good.to_uppercase()),
                    format!("seal={}&", &good[1..]),
                    "seal=&".into(),
                ];
                for seal in seals {
                    let body = format!("task={task}&verdict=7&text=No&{seal}at=");
                    let answer = pages.post(path, &body).await;
                    assert_eq!(answer.status, StatusCode::CONFLICT, "{body}");
                    assert_eq!(answer.body, NOT_THIS_BOX);
                }
                let answer = pages.decide((path, name), (task, 7), "text=No&at=").await;
                assert_eq!(answer.status, StatusCode::SEE_OTHER);
            }
        })
        .await;
    }
}
