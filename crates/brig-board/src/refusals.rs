use std::fmt::Write;

use brig_coordinator::{RefusalRow, ShownRefusals, Update};
use brig_domain::{RefusalGroup, RefusalRowKind, TaskId};
use brig_proto::worker::Refusal;
use serde::Deserialize;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::see_other;
use topcoat::router::request::uri;
use topcoat::router::response::{IntoResponse, Response};
use topcoat::router::{StatusCode, page, route};
use topcoat::runtime::{PrefetchMode, connected, link_attrs};
use topcoat::view::{View, component, emit, live, view};

use crate::address::{Address, View as BoardView};
use crate::counts::count_in_a_tab;
use crate::decisions::{only_on_what_there_is, sends};
use crate::follow_ups::{MOST_DRAWN, more_than};
use crate::leftovers::leftovers;
use crate::page::frame;
use crate::panel::time;
use crate::seal::seal_of;
use crate::session::{SignedInUpdates, coordinator, logged};
use crate::troubles::troubles;

const MARK: &str = "mark-refusals-seen";
const NOT_THIS_PAGE: &str = "This did not come from a page that you opened since you last signed in to \
                             the board. Nothing was marked. Reload the page and press again.";

#[page("/refusals")]
async fn refusals_and_leftovers(cx: &Cx) -> Result<impl View> {
    let query = uri(cx).query().unwrap_or_default();
    let address = Address::from_query(BoardView::Refusals, query);
    only_on_what_there_is(cx, &address).await?;
    let (shown, kept) = (address.clone(), address.clone());
    Ok(view! {
        frame(
            address: address,
            <h1 class="unseen">"Refusals and leftovers"</h1>
            troubles()
            refusals(address: shown)
            leftovers(address: kept)
        )
    })
}

#[derive(PartialEq)]
struct Shown {
    all: usize,
    to_be_seen: usize,
    rows: Vec<RefusalRow>,
}

impl Shown {
    fn of(rows: Vec<RefusalRow>) -> Self {
        let all = rows.len();
        let (mut first, rest): (Vec<_>, Vec<_>) =
            rows.into_iter().partition(RefusalRow::is_to_be_seen);
        let to_be_seen = first.len();
        first.extend(rest);
        first.truncate(MOST_DRAWN);
        Self {
            all,
            to_be_seen,
            rows: first,
        }
    }

    fn heading(&self) -> String {
        match (self.all, self.to_be_seen) {
            (0, _) => "No Worker was refused anything yet".into(),
            (_, 0) => "No Refusals that you have not seen".into(),
            (_, 1) => "1 row of Refusals that you have not seen".into(),
            (_, count) => format!("{count} rows of Refusals that you have not seen"),
        }
    }

    fn in_a_form(&self) -> String {
        let mut shown = String::new();
        for row in &self.rows {
            let separator = if shown.is_empty() { "" } else { " " };
            let _ = write!(shown, "{separator}{}.{}", name_of(row), row.count);
        }
        shown
    }

    fn names_to_be_seen(&self) -> String {
        let rows = self.rows.iter().filter(|row| row.is_to_be_seen());
        rows.map(name_of).collect::<Vec<_>>().join(" ")
    }
}

fn name_of(row: &RefusalRow) -> String {
    format!("{}.{}", row.worker_id, row.kind.as_str())
}

fn from_a_form(shown: &str) -> Option<Vec<ShownRefusals>> {
    let rows = shown.split(' ').map(|row| {
        let (worker, rest) = row.split_once('.')?;
        let (kind, count) = rest.split_once('.')?;
        Some(ShownRefusals {
            worker_id: worker.parse().ok()?,
            kind: kind.parse().ok()?,
            count: count.parse().ok()?,
        })
    });
    rows.collect()
}

async fn read(cx: &Cx, updates: &SignedInUpdates<'_>) -> Result<Vec<RefusalRow>> {
    let coordinator = coordinator(cx);
    updates.read(|| coordinator.written_refusals()).await
}

fn count_to_be_seen(rows: &[RefusalRow]) -> usize {
    rows.iter().filter(|row| row.is_to_be_seen()).count()
}

const fn changes_a_row(update: Update) -> bool {
    matches!(update, Update::Refusals | Update::Workers)
}

#[component]
pub async fn how_many_to_be_seen(cx: &Cx) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        let mut count = count_to_be_seen(&read(cx, &updates).await?);
        loop {
            let token = emit! {
                if count > 0 {
                    " "
                    count_in_a_tab(id: "refusal-count", count: count, is_to_be_seen: true)
                    <span class="unseen">" not seen"</span>
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(|update| update == Update::Refusals).await?;
                let now = count_to_be_seen(&read(cx, &updates).await?);
                if now != count {
                    count = now;
                    break;
                }
            }
        }
    })
}

#[component]
async fn refusals(cx: &Cx, address: Address) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        let mut shown = Shown::of(read(cx, &updates).await?);
        loop {
            let token = emit! {
                <section class="project" id="refusals">
                    <h2 tabindex="-1">(shown.heading())</h2>
                    <p class="hint">
                        "Brig said no to these requests, and nothing came of them. Each row is one \
                         Worker and one kind."
                    </p>
                    if shown.to_be_seen > 0 {
                        mark(shown: &shown, address: &address)
                    }
                    if !shown.rows.is_empty() {
                        <ol class="refusals">
                            for row in &shown.rows {
                                refusal(row: row, address: &address)
                            }
                        </ol>
                    }
                    if let Some(more) = more_than(shown.all, &shown.rows) {
                        <p class="hint" id="more-refusals">
                            (more)
                            " Those that you have not seen come first. "
                            <code>"brig refusal list"</code>
                            " lists every one."
                        </p>
                    }
                </section>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(changes_a_row).await?;
                let now = Shown::of(read(cx, &updates).await?);
                if now != shown {
                    shown = now;
                    break;
                }
            }
        }
    })
}

#[component]
async fn mark(cx: &Cx, shown: &Shown, address: &Address) -> Result<impl View> {
    let rows = shown.in_a_form();
    let most = shown.rows.len();
    Ok(view! {
        <form
            method="post"
            action="/mark-refusals-seen"
            class="mark-seen"
            data-seen=(shown.names_to_be_seen())
        >
            <input type="hidden" name="seal" value=(seal_of(cx, MARK, TaskId(0), &rows))>
            <input type="hidden" name="rows" value=(&rows)>
            <input type="hidden" name="at" value=(address.not_adding(address.view.id()))>
            sends(name: "Mark all seen", is_current: true, short: None)
            <span class="dim">
                if shown.to_be_seen > most {
                    "Only the first "
                    (most.to_string())
                    " are shown, and only those are marked. "
                }
                "It cannot be undone. A row counts again when there is a new Refusal in it."
            </span>
        </form>
    })
}

#[component]
async fn refusal(cx: &Cx, row: &RefusalRow, address: &Address) -> Result<impl View> {
    let latest = latest(row);
    Ok(view! {
        <li id=(format!("refusals-{}-{}", row.worker_id, row.kind.as_str()))>
            <p class="about">
                <strong>(kind_in_words(row.kind))</strong>
                if row.is_to_be_seen() {
                    " "
                    <span class="tag" data-tone="you">"Not seen"</span>
                }
            </p>
            <p>
                "Worker "
                <strong>(&row.worker)</strong>
                if row.is_removed {
                    ", removed since"
                }
                ": "
                if row.count == 1 {
                    "once, at "
                    time(at: row.first_at)
                } else {
                    (row.count.to_string())
                    " times, first at "
                    time(at: row.first_at)
                    ", last at "
                    time(at: row.last_at)
                }
            </p>
            if !latest.is_empty() || row.task.is_some() {
                <p class="dim">
                    "The last one: "
                    (&latest)
                    if let Some(task) = row.task {
                        if !latest.is_empty() {
                            ", "
                        }
                        "on "
                        <a (link_attrs(cx, address.picking(task), PrefetchMode::Never))>
                            "Task "
                            (task.to_string())
                        </a>
                    }
                </p>
            }
            if let Some(why) = why_it_never_counts(row.kind.group()) {
                <p class="dim">"It never counts: " (why)</p>
            }
        </li>
    })
}

fn latest(row: &RefusalRow) -> String {
    let reason = row.reason.map(|reason| Refusal::from(reason).to_string());
    let call = row.call.as_ref().map(|call| format!("call {call}"));
    let field = row.field.as_ref().map(|field| format!("field {field}"));
    let parts = [call, reason, field];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

const fn kind_in_words(kind: RefusalRowKind) -> &'static str {
    match kind {
        RefusalRowKind::Identity => "Failed token check: no token, or not the one of this Worker",
        RefusalRowKind::UnknownCall => "A call that no Worker may make",
        RefusalRowKind::Rate => "More calls than a Worker may make in that time",
        RefusalRowKind::Version => "Another version of the protocol",
        RefusalRowKind::Size => "A message over the size limit",
        RefusalRowKind::Malformed => "A malformed request",
        RefusalRowKind::NotAllowed => "A Task or an Attachment that this Worker may not name",
        RefusalRowKind::Count => "One more of something than a Worker may have",
        RefusalRowKind::OutOfOrder => "A call that did not fit where the Worker stood",
        RefusalRowKind::TryAgain => "Told to try the same call again",
        RefusalRowKind::CoordinatorsFault => "The Coordinator failed",
        RefusalRowKind::ConnectionOverCap => "More connections than a Worker may have",
        RefusalRowKind::HandshakeTimeout => "A connection that took too long to begin",
        RefusalRowKind::KeepaliveTimeout => "A connection that stopped answering",
        RefusalRowKind::ResetFlood => "A connection with too many requests that had to be reset",
        RefusalRowKind::Http1Request => "A connection that did not speak HTTP/2",
    }
}

const fn why_it_never_counts(group: RefusalGroup) -> Option<&'static str> {
    match group {
        RefusalGroup::Boundary => None,
        RefusalGroup::Loop => Some("the factory loop works as it should."),
        RefusalGroup::Own => Some("this was not the Worker\u{2019}s fault. The log says more."),
        RefusalGroup::ConnectionEvent => Some("it can happen to an honest Worker."),
    }
}

#[derive(Deserialize)]
struct Mark {
    rows: String,
    seal: Option<String>,
    at: String,
}

#[route(POST "/mark-refusals-seen")]
async fn mark_refusals_seen(cx: &Cx, Form(sent): Form<Mark>) -> Result<Response> {
    if sent.seal != Some(seal_of(cx, MARK, TaskId(0), &sent.rows)) {
        return (StatusCode::CONFLICT, NOT_THIS_PAGE).into_response(cx);
    }
    let Some(shown) = from_a_form(&sent.rows) else {
        return StatusCode::BAD_REQUEST.into_response(cx);
    };
    logged(coordinator(cx).mark_refusals_seen(shown).await)?;
    let address = Address::from_link(&sent.at);
    let address = address.unwrap_or(Address::of(BoardView::Refusals));
    see_other(address.not_adding(address.view.id())).into_response(cx)
}

#[cfg(test)]
mod tests {
    use brig_proto::worker::RefusalReason;
    use jiff::Timestamp;
    use topcoat::router::{Method, header};

    use super::*;
    use crate::all_tasks::tests::{panel, part};
    use crate::server::tests::{Answer, Pages, on_pages, on_pages_of_scenario};

    fn row(worker_id: i64, kind: RefusalRowKind) -> RefusalRow {
        RefusalRow {
            worker_id,
            worker: format!("worker-{worker_id}"),
            is_removed: false,
            kind,
            count: 3,
            first_at: Timestamp::UNIX_EPOCH,
            last_at: Timestamp::UNIX_EPOCH,
            is_seen: false,
            call: None,
            reason: None,
            task: None,
            field: None,
        }
    }

    fn field<'a>(page: &'a str, name: &str) -> &'a str {
        part(page, &format!("name=\"{name}\" value=\""), "\"")
    }

    async fn presses(pages: &Pages, page: &str) -> Answer {
        let (seal, rows) = (field(page, "seal"), field(page, "rows"));
        let body = format!(
            "seal={seal}&rows={}&at=/refusals?task=1",
            rows.replace(' ', "+")
        );
        pages.post("/mark-refusals-seen", &body).await
    }

    #[test]
    fn rows_to_be_seen_come_first_and_no_more_are_drawn_than_the_most() {
        let mut rows = Vec::new();
        for worker in 0..60 {
            rows.push(row(worker, RefusalRowKind::OutOfOrder));
            rows.push(row(worker, RefusalRowKind::Rate));
        }
        rows[119].is_seen = true;
        let shown = Shown::of(rows);
        assert_eq!((shown.all, shown.to_be_seen), (120, 59));
        assert_eq!(shown.rows.len(), MOST_DRAWN);
        assert!(shown.rows[..59].iter().all(RefusalRow::is_to_be_seen));
        assert_eq!(shown.rows[58].worker_id, 58);
        assert_eq!(shown.rows[59].kind, RefusalRowKind::OutOfOrder);
        assert_eq!(shown.names_to_be_seen().split(' ').count(), 59);
        let sent = from_a_form(&shown.in_a_form()).unwrap();
        assert_eq!(sent.len(), MOST_DRAWN);
        let first = ShownRefusals {
            worker_id: 0,
            kind: RefusalRowKind::Rate,
            count: 3,
        };
        assert_eq!(sent[0], first);
    }

    #[test]
    fn the_latest_detail_is_in_words() {
        let bare = row(1, RefusalRowKind::Identity);
        assert_eq!(latest(&bare), "");
        let full = RefusalRow {
            call: Some("AddAttachment".into()),
            reason: Some(RefusalReason::Field),
            field: Some("text".into()),
            ..bare
        };
        let expected = "call AddAttachment, a field does not hold what it should, field text";
        assert_eq!(latest(&full), expected);
    }

    #[test]
    fn what_a_form_cannot_mean_is_nothing() {
        for rows in [
            "",
            "1",
            "1.rate",
            "1.rate.x",
            "x.rate.1",
            "1.rats.1",
            "1.rate.1 ",
        ] {
            assert_eq!(from_a_form(rows), None, "{rows}");
        }
    }

    #[tokio::test]
    async fn every_view_counts_the_rows_to_be_seen_and_no_panel_speaks_of_them() {
        on_pages_of_scenario("refusals", async |pages| {
            for view in ["/in-progress", "/tasks", "/follow-ups", "/refusals"] {
                let page = pages.read(&format!("{view}?task=1")).await;
                assert!(page.contains("id=\"refusal-count\">1</span>"), "{page}");
                let panel = panel(&page).replace("href=\"/refusals", "");
                assert!(!panel.to_lowercase().contains("refus"), "{panel}");
            }
            let page = pages.read("/refusals").await;
            assert!(
                page.contains(">1 row of Refusals that you have not seen<"),
                "{page}"
            );
            assert!(page.contains("removed since"), "{page}");
            assert_eq!(page.matches(">Not seen<").count(), 1, "{page}");
            assert_eq!(page.matches("It never counts: ").count(), 3, "{page}");
            assert!(!page.contains("a-guess"), "{page}");
            let rows = part(&page, "<ol class=\"refusals\">", "</ol>");
            assert!(!rows.contains("4242"), "{rows}");
        })
        .await;
    }

    #[tokio::test]
    async fn only_what_the_page_showed_is_marked() {
        on_pages_of_scenario("refusals", async |pages| {
            let page = pages.read("/refusals").await;
            let answer = presses(&pages, &page).await;
            assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
            let to = answer.header(header::LOCATION);
            assert_eq!(to, Some("/refusals?task=1#view-refusals"));
            assert_eq!(pages.coordinator.unseen_refusals().await.unwrap(), 0);
            let after = pages.read("/refusals").await;
            assert!(!after.contains("id=\"refusal-count\""), "{after}");
            assert!(!after.contains("data-seen="), "{after}");
            assert!(
                after.contains(">No Refusals that you have not seen<"),
                "{after}"
            );
            let again = presses(&pages, &page).await;
            assert_eq!(again.status, StatusCode::SEE_OTHER);
        })
        .await;
    }

    #[tokio::test]
    async fn only_the_rows_a_page_of_this_session_showed_can_be_sent() {
        on_pages_of_scenario("refusals", async |pages| {
            let page = pages.read("/refusals").await;
            let (seal, rows) = (field(&page, "seal"), field(&page, "rows"));
            let more = rows.replacen(".2", ".3", 1);
            assert_ne!(more, rows);
            for (seal, rows) in [
                ("", rows),
                (seal, &*more),
                (&*seal.to_uppercase(), rows),
                (&*pages.seal(MARK, 1, rows), rows),
                (&*pages.seal("add", 0, rows), rows),
            ] {
                let body = format!("seal={seal}&rows={}&at=", rows.replace(' ', "+"));
                let answer = pages.post("/mark-refusals-seen", &body).await;
                assert_eq!(answer.status, StatusCode::CONFLICT, "{body}");
                assert_eq!(answer.body, NOT_THIS_PAGE);
            }
            let sealed = pages.seal(MARK, 0, "1.rats.1");
            let body = format!("seal={sealed}&rows=1.rats.1&at=");
            let answer = pages.post("/mark-refusals-seen", &body).await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST);
            assert_eq!(pages.coordinator.unseen_refusals().await.unwrap(), 1);
        })
        .await;
    }

    #[tokio::test]
    async fn leftovers_are_listed_with_their_tasks_paths_and_commands() {
        on_pages_of_scenario("refusals", async |pages| {
            let page = pages.read("/refusals").await;
            let leftovers = pages.coordinator.leftovers().await.unwrap();
            let [commit, worktree] = &leftovers[..] else {
                panic!("{leftovers:?}");
            };
            assert!(page.contains(">2 Leftovers<"), "{page}");
            for (leftover, title) in [
                (commit, "Try out a queue for the webhooks"),
                (worktree, "Retry failed webhooks"),
            ] {
                let item = part(&page, &format!("id=\"leftover-{}\"", leftover.id), "</li>");
                assert!(item.contains(title), "{item}");
                assert!(item.contains(leftover.path.to_str().unwrap()), "{item}");
                let command = format!(">brig leftover delete {}</code>", leftover.id);
                assert!(item.contains(&command), "{item}");
                let review = format!(">brig review {}</code>", leftover.task);
                assert_eq!(item.contains(&review), leftover.commit.is_some(), "{item}");
            }
            assert!(
                page.contains(commit.commit.as_ref().unwrap().as_str()),
                "{page}"
            );
            assert!(!page.contains("id=\"troubles\""), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn an_empty_view_says_so() {
        on_pages(async |pages| {
            let page = pages.read("/refusals").await;
            assert!(
                page.contains(">No Worker was refused anything yet<"),
                "{page}"
            );
            assert!(page.contains(">There are no Leftovers<"), "{page}");
            assert!(!page.contains("id=\"refusal-count\""), "{page}");
            assert!(!page.contains("data-seen="), "{page}");
            let answer = pages.ask(Method::GET, "/mark-refusals-seen").await;
            assert_eq!(answer.status, StatusCode::METHOD_NOT_ALLOWED);
        })
        .await;
    }
}
