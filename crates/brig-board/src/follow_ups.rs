use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt::Write;

use brig_coordinator::{ChangeError, Door, FollowUp, ReadError, TaskSummary, Update};
use brig_domain::{
    AttachmentId, AttachmentLabel, FollowUpFilter, RenderedMarkdown, TaskFilter, TaskId,
    summary_line, with_hidden_shown,
};
use serde::Deserialize;
use tokio::task::spawn_blocking;
use topcoat::Result;
use topcoat::context::{Cx, try_context};
use topcoat::router::content::Form;
use topcoat::router::error::see_other;
use topcoat::router::request::uri;
use topcoat::router::response::{IntoResponse, Response, response_headers};
use topcoat::router::{HeaderName, HeaderValue, StatusCode, page, route};
use topcoat::runtime::{PrefetchMode, SignalValues, connected, link_attrs};
use topcoat::view::{Unescaped, View, ViewExt, component, emit, live, view};

use crate::adding::{Choices, form, no_form, offer, why_no_form};
use crate::address::{ADDED, Adding, Address, DEALT_WITH, View as BoardView, follow_up_id};
use crate::counts::count_in_a_tab;
use crate::decisions::only_on_what_there_is;
use crate::links::{pull_request_or_requests, pull_requests, urls_of};
use crate::page::frame;
use crate::session::{SignedInUpdates, coordinator, logged};

const MOST_BYTES_OF_ONE: u64 = 64 * 1024;
const MOST_BYTES: u64 = 512 * 1024;
const MOST_ELEMENTS: usize = 20_000;
const MOST_LINES: usize = 50_000;
pub const MOST_DRAWN: usize = 100;

#[page("/follow-ups")]
async fn every_follow_up(cx: &Cx) -> Result<impl View> {
    let query = uri(cx).query().unwrap_or_default();
    let address = Address::from_query(BoardView::FollowUps, query);
    only_on_what_there_is(cx, &address).await?;
    let is_form = matches!(address.adding, Some(Adding::Form(_)));
    if is_form && try_context::<SignalValues>(cx).is_none() {
        return Err(see_other(address.not_adding(address.view.id())).into());
    }
    let shown = address.clone();
    Ok(view! {
        frame(address: address, list(address: shown))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Open,
    DealtWith,
    Became(TaskId),
}

#[derive(PartialEq)]
pub struct Item {
    pub id: AttachmentId,
    pub worker: String,
    pub task: TaskId,
    pub title: String,
    pub project: String,
    pub repository: Option<String>,
    pub pull_requests: Vec<String>,
    pub standing: Standing,
    pub bytes: u64,
    pub lines: Option<usize>,
    opening: Option<String>,
    is_laid_out: bool,
    has_hidden: bool,
}

#[derive(PartialEq)]
struct Shown {
    to_deal_with: usize,
    open: Vec<Item>,
    dealt_with: usize,
    folded: Vec<Item>,
    choices: Option<Choices>,
    added: Option<(AttachmentId, TaskId, String)>,
}

impl Item {
    fn of(follow_up: FollowUp, tasks: &[TaskSummary]) -> Option<Self> {
        let at = tasks.binary_search_by_key(&follow_up.task, |task| task.id);
        let task = tasks.get(at.ok()?)?;
        Some(Self {
            id: follow_up.id,
            worker: follow_up.worker,
            task: task.id,
            title: task.title.clone(),
            project: task.project.clone(),
            repository: task.repository.clone(),
            pull_requests: urls_of(&task.pull_requests),
            standing: match (follow_up.is_dealt_with, follow_up.became) {
                (false, _) => Standing::Open,
                (true, None) => Standing::DealtWith,
                (true, Some(task)) => Standing::Became(task),
            },
            bytes: follow_up.bytes,
            lines: None,
            opening: None,
            is_laid_out: false,
            has_hidden: false,
        })
    }
}

struct Size {
    lines: usize,
    has_hidden: bool,
}

#[derive(Default)]
struct Documents {
    sizes: BTreeMap<AttachmentId, Size>,
    laid_out: BTreeMap<AttachmentId, RenderedMarkdown>,
    openings: BTreeMap<AttachmentId, String>,
}

impl Documents {
    async fn lay_out(
        &mut self,
        cx: &Cx,
        updates: &SignedInUpdates<'_>,
        items: &mut [Item],
    ) -> Result<()> {
        let (mut bytes, mut elements, mut lines) = (MOST_BYTES, MOST_ELEMENTS, MOST_LINES);
        for item in items {
            if item.bytes > MOST_BYTES_OF_ONE {
                continue;
            }
            let id = item.id;
            let size = match self.sizes.entry(id) {
                Entry::Occupied(size) => size.into_mut(),
                Entry::Vacant(place) => {
                    let (_, text) = updates.read(|| coordinator(cx).attachment(id)).await?;
                    place.insert(Size {
                        lines: text.split('\n').count(),
                        has_hidden: with_hidden_shown(&text) != text,
                    })
                }
            };
            item.has_hidden = size.has_hidden;
            item.lines = Some(size.lines);
            let left = bytes.checked_sub(item.bytes);
            let Some(left) = left.zip(lines.checked_sub(size.lines)) else {
                continue;
            };
            (bytes, lines) = left;
            let html = match self.laid_out.entry(id) {
                Entry::Occupied(laid_out) => laid_out.into_mut(),
                Entry::Vacant(place) => {
                    let (_, text) = updates.read(|| coordinator(cx).attachment(id)).await?;
                    let lay_out = move || RenderedMarkdown::of_one_among_others(&text, id);
                    place.insert(spawn_blocking(lay_out).await?)
                }
            };
            let left = elements.checked_sub(html.elements());
            if let Some(left) = left.filter(|_| !html.is_as_written()) {
                elements = left;
                item.is_laid_out = true;
            }
        }
        Ok(())
    }

    async fn open_the_rest(
        &mut self,
        cx: &Cx,
        updates: &SignedInUpdates<'_>,
        items: &mut [Item],
    ) -> Result<()> {
        for item in items.iter_mut().filter(|item| !item.is_laid_out) {
            if !self.openings.contains_key(&item.id) {
                let openings = updates.read(|| {
                    let coordinator = coordinator(cx);
                    coordinator.openings_of_attachments(item.task, None)
                });
                let openings = openings.await?.into_iter();
                let openings = openings.map(|(id, opening)| (id, summary_line(&opening)));
                self.openings.extend(openings);
            }
            item.opening = self.openings.get(&item.id).cloned();
        }
        Ok(())
    }

    fn html(&self, id: AttachmentId) -> Unescaped<String> {
        let html = self.laid_out.get(&id);
        let html = html.map_or("", RenderedMarkdown::as_str);
        Unescaped::new_unchecked(html.to_owned())
    }
}

async fn read(
    cx: &Cx,
    updates: &SignedInUpdates<'_>,
    address: &Address,
    documents: &mut Documents,
) -> Result<Shown> {
    let coordinator = coordinator(cx);
    let all = FollowUpFilter {
        includes_dealt_with: true,
        ..FollowUpFilter::default()
    };
    let follow_ups = updates.read(|| coordinator.follow_ups(&all)).await?;
    let everything = TaskFilter::default();
    let tasks = updates.read(|| coordinator.tasks(&everything)).await?;
    let items = follow_ups.into_iter();
    let items: Vec<_> = items.filter_map(|each| Item::of(each, &tasks)).collect();
    let added = match address.adding {
        Some(Adding::Done(id)) => items.iter().find_map(|item| match item.standing {
            Standing::Became(task) if item.id == id => {
                let made = tasks.iter().find(|each| each.id == task)?;
                Some((id, task, made.project.clone()))
            }
            _ => None,
        }),
        _ => None,
    };
    let is_to_add = |item: &Item| address.adding == Some(Adding::Form(item.id));
    let is_open = |item: &Item| item.standing == Standing::Open;
    let to_deal_with = items.iter().filter(|item| is_open(item)).count();
    let dealt_with = items.len() - to_deal_with;
    let (mut open, mut folded): (Vec<_>, Vec<_>) = items
        .into_iter()
        .partition(|item| is_open(item) || is_to_add(item));
    draw_at_most(MOST_DRAWN, &mut open, is_to_add);
    if address.shows_dealt_with {
        folded.reverse();
        folded.truncate(MOST_DRAWN);
    } else {
        folded.clear();
    }
    documents.lay_out(cx, updates, &mut open).await?;
    documents.open_the_rest(cx, updates, &mut open).await?;
    documents.open_the_rest(cx, updates, &mut folded).await?;
    let choices = match open.iter().find(|item| is_to_add(item)) {
        Some(item) if why_no_form(item).is_none() => Some(Choices::read(cx, updates, item).await?),
        _ => None,
    };
    Ok(Shown {
        to_deal_with,
        open,
        dealt_with,
        folded,
        choices,
        added,
    })
}

fn draw_at_most(most: usize, items: &mut Vec<Item>, is_needed: impl Fn(&Item) -> bool) {
    let mut drawn = 0;
    items.retain(|item| {
        drawn += 1;
        drawn <= most || is_needed(item)
    });
}

const fn changes_a_follow_up(update: Update) -> bool {
    matches!(
        update,
        Update::Task(_) | Update::Project | Update::Repositories
    )
}

#[component]
pub async fn how_many_to_deal_with(cx: &Cx) -> Result<impl View> {
    Ok(live! {
        let coordinator = coordinator(cx);
        let mut updates = SignedInUpdates::follow(cx).await?;
        let open = FollowUpFilter::default();
        let mut count = updates.read(|| coordinator.follow_ups(&open)).await?.len();
        loop {
            let token = emit! {
                if count > 0 {
                    " "
                    count_in_a_tab(id: "follow-up-count", count: count, is_to_be_seen: false)
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(|update| matches!(update, Update::Task(_))).await?;
                let now = updates.read(|| coordinator.follow_ups(&open)).await?.len();
                if now != count {
                    count = now;
                    break;
                }
            }
        }
    })
}

#[component]
async fn list(cx: &Cx, address: Address) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        let mut documents = Documents::default();
        let mut shown = read(cx, &updates, &address, &mut documents).await?;
        loop {
            let token = emit! {
                <h1 class="unseen">"Follow-ups"</h1>
                if let Some((follow_up, task, project)) = &shown.added {
                    <p class="notice" id=(ADDED) role="status" tabindex="-1">
                        <strong>
                            "Added as "
                            <a (link_attrs(cx, address.picking(*task), PrefetchMode::Never))>
                                "Task "
                                (task.to_string())
                            </a>
                            " to Project "
                            (project)
                        </strong>
                        ". Follow-up "
                        (follow_up.to_string())
                        " is dealt with."
                    </p>
                }
                <section class="project" id="to-deal-with">
                    <h2 tabindex="-1">(how_many(&shown))</h2>
                    if shown.to_deal_with + shown.dealt_with == 0 {
                        <p class="dim">
                            "A Worker hands one in when it notices further work on a Task."
                        </p>
                    }
                    if !shown.open.is_empty() {
                        <ol class="follow-ups" id="follow-ups-to-deal-with">
                            for item in &shown.open {
                                to_deal_with(
                                    item: item,
                                    html: documents.html(item.id),
                                    choices: shown.choices.as_ref().filter(|it| it.of == item.id),
                                    address: &address,
                                )
                            }
                        </ol>
                    }
                    if let Some(more) = more_than(shown.to_deal_with, &shown.open) {
                        <p class="hint" id="more-to-deal-with">
                            (more)
                            " They come up here as you deal with the ones above. "
                            <code>"brig follow-up list"</code>
                            " lists every one."
                        </p>
                    }
                </section>
                if shown.dealt_with > 0 {
                    <section class="project" id="dealt-with-follow-ups">
                        <h2 class="fold" tabindex="-1">
                            <a
                                id=(DEALT_WITH)
                                (link_attrs(cx, address.turning_dealt_with(), PrefetchMode::Never))
                                aria-expanded=(if address.shows_dealt_with { "true" } else { "false" })
                            >
                                "Dealt with ("
                                (shown.dealt_with.to_string())
                                ")"
                            </a>
                        </h2>
                        if !shown.folded.is_empty() {
                            <ol class="follow-ups past" id="follow-ups-dealt-with">
                                for item in &shown.folded {
                                    dealt_with(item: item, address: &address)
                                }
                            </ol>
                            if let Some(more) = more_than(shown.dealt_with, &shown.folded) {
                                <p class="hint" id="more-dealt-with">
                                    (more)
                                    " "
                                    <code>"brig follow-up list --all"</code>
                                    " lists every one, and "
                                    <code>"brig follow-up undo"</code>
                                    " with its number undoes one."
                                </p>
                            }
                        }
                    </section>
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(changes_a_follow_up).await?;
                let now = read(cx, &updates, &address, &mut documents).await?;
                if now != shown {
                    shown = now;
                    break;
                }
            }
        }
    })
}

pub fn more_than<T>(all: usize, drawn: &[T]) -> Option<String> {
    match all.saturating_sub(drawn.len()) {
        0 => None,
        1 => Some("There is 1 more, which is not shown.".into()),
        more => Some(format!("There are {more} more, which are not shown.")),
    }
}

fn how_many(shown: &Shown) -> String {
    match (shown.to_deal_with, shown.dealt_with) {
        (0, 0) => "There are no Follow-ups yet".into(),
        (0, _) => "Every Follow-up is dealt with".into(),
        (1, _) => "1 Follow-up to deal with".into(),
        (count, _) => format!("{count} Follow-ups to deal with"),
    }
}

#[component]
async fn origin(cx: &Cx, item: &Item, address: &Address) -> Result<impl View> {
    Ok(view! {
        <h3 id=(follow_up_id(item.id)) tabindex="-1">"Follow-up " (item.id.to_string())</h3>
        <p class="origin">
            "Written by "
            <strong>"Worker " (&item.worker)</strong>
            " on "
            <a (link_attrs(cx, address.picking(item.task), PrefetchMode::Never))>
                "Task "
                (item.task.to_string())
                ": "
                (&item.title)
            </a>
            <span class="dim">" in " (&item.project)</span>
        </p>
        if !item.pull_requests.is_empty() {
            <p class="dim">
                (pull_request_or_requests(item.pull_requests.len()))
                " of that Task: "
                pull_requests(
                    urls: &item.pull_requests,
                    id: format!("{}-pull-request", follow_up_id(item.id)),
                )
            </p>
        }
    })
}

#[component]
async fn summary(cx: &Cx, item: &Item, address: &Address) -> Result<impl View> {
    let opening = item.opening.as_deref().unwrap_or_default();
    Ok(view! {
        <blockquote
            class="document"
            data-untrusted=""
            aria-label=(format!("The start of what Worker {} wrote", item.worker))
        >
            (opening)
        </blockquote>
        <p>
            <a
                (link_attrs(cx, address.reading(item.task, item.id), PrefetchMode::Never))
            >
                "Read all of Follow-up "
                (item.id.to_string())
            </a>
        </p>
    })
}

#[component]
async fn to_deal_with(
    cx: &Cx,
    item: &Item,
    html: Unescaped<String>,
    choices: Option<&Choices>,
    address: &Address,
) -> Result<impl View> {
    let why_no_form = why_no_form(item);
    Ok(view! {
        <li id=(format!("item-{}", item.id))>
            origin(item: item, address: address)
            if item.is_laid_out {
                <article
                    class="document"
                    aria-label=(format!("Written by Worker {}", item.worker))
                    data-untrusted=""
                >
                    (html)
                </article>
            } else {
                <p class="hint">
                    "There is too much to lay out all of it here. This is only the start of it."
                </p>
                summary(item: item, address: address)
            }
            if item.has_hidden {
                <p class="hint">
                    "There are characters in it that are not drawn. Add as Task and Copy write them \
                     out, such as [U+200B]."
                </p>
            }
            if let Some(why) = &why_no_form {
                no_form(item: item, why: why)
            }
            if item.standing == Standing::Open {
                <div class="choice">
                    if choices.is_none() && why_no_form.is_none() {
                        offer(follow_up: item.id, address: address)
                    }
                    copy(follow_up: item.id)
                    mark(follow_up: item.id, is_dealt_with: true, address: address)
                </div>
            } else {
                how_it_stands(item: item, address: address)
            }
            if let Some(choices) = choices {
                form(item: item, choices: choices, address: address)
            }
        </li>
    }
    .boxed())
}

#[component]
async fn dealt_with(cx: &Cx, item: &Item, address: &Address) -> Result<impl View> {
    Ok(view! {
        <li id=(format!("item-{}", item.id))>
            origin(item: item, address: address)
            summary(item: item, address: address)
            how_it_stands(item: item, address: address)
        </li>
    })
}

#[component]
async fn how_it_stands(cx: &Cx, item: &Item, address: &Address) -> Result<impl View> {
    Ok(view! {
        <p>
            if let Standing::Became(task) = item.standing {
                "It became "
                <a (link_attrs(cx, address.picking(task), PrefetchMode::Never))>
                    "Task "
                    (task.to_string())
                </a>
                ". Undoing that leaves the Task as it is."
            } else {
                "It was marked as dealt with."
            }
        </p>
        <div class="choice">
            copy(follow_up: item.id)
            mark(follow_up: item.id, is_dealt_with: false, address: address)
        </div>
    })
}

#[component]
async fn copy(cx: &Cx, follow_up: AttachmentId) -> Result<impl View> {
    Ok(view! {
        <button type="button" data-follow-up=(follow_up.to_string())>
            "Copy"
            <span class="unseen">" Follow-up " (follow_up.to_string())</span>
        </button>
    })
}

#[component]
async fn mark(
    cx: &Cx,
    follow_up: AttachmentId,
    is_dealt_with: bool,
    address: &Address,
) -> Result<impl View> {
    Ok(view! {
        <form
            method="post"
            action="/mark-follow-up"
            id=(format!("mark-{follow_up}"))
            data-mark=(follow_up.to_string())
        >
            <input type="hidden" name="follow_up" value=(follow_up.to_string())>
            <input
                type="hidden"
                name="is_dealt_with"
                value=(if is_dealt_with { "true" } else { "false" })
            >
            <input type="hidden" name="at" value=(address.not_adding(address.view.id()))>
            <button type="submit">
                if is_dealt_with {
                    "Dealt with"
                } else {
                    "Undo"
                }
                <span class="unseen">" Follow-up " (follow_up.to_string())</span>
            </button>
        </form>
    })
}

#[derive(Deserialize)]
struct Mark {
    follow_up: i64,
    is_dealt_with: bool,
    at: String,
}

#[route(POST "/mark-follow-up")]
async fn mark_follow_up(cx: &Cx, Form(sent): Form<Mark>) -> Result<Response> {
    let address = Address::from_link(&sent.at);
    let address = address.unwrap_or(Address::of(BoardView::FollowUps));
    let coordinator = coordinator(cx).clone();
    let marked = tokio::spawn(async move {
        let id = AttachmentId(sent.follow_up);
        let marked = coordinator.mark_follow_up(id, sent.is_dealt_with, Door::Board);
        marked.await
    });
    match marked.await? {
        Ok(()) => see_other(address.not_adding(address.view.id())).into_response(cx),
        Err(error @ (ChangeError::Unknown(_) | ChangeError::NotAFollowUp { .. })) => {
            let words = format!("{error}. Nothing was changed.");
            (StatusCode::BAD_REQUEST, words).into_response(cx)
        }
        Err(error) => Ok(logged(Err(error))?),
    }
}

#[route(GET "/follow-up-text")]
async fn text_to_copy(cx: &Cx) -> Result<Response> {
    let query = uri(cx).query().unwrap_or_default();
    let id = query.strip_prefix("id=").and_then(|id| id.parse().ok());
    let found = match id {
        None => None,
        Some(id) => read_to_copy(cx, AttachmentId(id)).await?,
    };
    let Some(words) = found else {
        return (StatusCode::NOT_FOUND, "There is no such Follow-up.").into_response(cx);
    };
    response_headers(cx).append(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    words.into_response(cx)
}

fn fence_around(text: &str) -> String {
    let runs = text.split(|character| character != '`').map(str::len);
    "`".repeat(runs.max().unwrap_or(0).max(2) + 1)
}

async fn read_to_copy(cx: &Cx, id: AttachmentId) -> Result<Option<String>> {
    let coordinator = coordinator(cx);
    let (attachment, text) = match coordinator.attachment(id).await {
        Ok(read) => read,
        Err(ReadError::Unknown(_)) => return Ok(None),
        Err(error) => return Ok(logged(Err(error))?),
    };
    let writer = attachment.worker;
    let Some(writer) = writer.filter(|_| attachment.label == AttachmentLabel::FollowUp) else {
        return Ok(None);
    };
    let task = logged(coordinator.task(attachment.task).await)?.summary;
    let title = with_hidden_shown(&task.title);
    let on = format!("on Task {}: {title}", task.id);
    let mut words = format!("Follow-up {id}, written by Worker {writer} {on}\n");
    for opened in task.pull_requests {
        let _ = writeln!(words, "Pull request of that Task: {}", opened.url);
    }
    words.push_str("All that the Worker wrote is between the two lines of backticks.\n\n");
    let text = with_hidden_shown(&text);
    let fence = fence_around(&text);
    let _ = write!(words, "{fence}\n{text}");
    if !text.ends_with('\n') {
        words.push('\n');
    }
    let _ = writeln!(words, "{fence}");
    Ok(Some(words))
}

#[cfg(test)]
mod tests {
    use brig_coordinator::Change;
    use brig_domain::HistoryFilter;
    use topcoat::router::{Method, header};

    use super::*;
    use crate::all_tasks::tests::part;
    use crate::links::tests::links_outside;
    use crate::server::tests::{Pages, on_pages, on_pages_of_scenario};

    async fn every(pages: &Pages) -> Vec<FollowUp> {
        let all = FollowUpFilter {
            includes_dealt_with: true,
            ..FollowUpFilter::default()
        };
        pages.coordinator.follow_ups(&all).await.unwrap()
    }

    fn item(page: &str, id: AttachmentId) -> &str {
        part(
            page,
            &format!("<li id=\"item-{id}\">"),
            "</li><li id=\"item-",
        )
    }

    fn with_an_end(page: &str) -> String {
        page.replace("</li></ol></section>", "</li><li id=\"item-end\">")
    }

    async fn mark(pages: &Pages, id: AttachmentId, is_dealt_with: bool) {
        let at = "at=/follow-ups?task=1";
        let body = format!("follow_up={id}&is_dealt_with={is_dealt_with}&{at}");
        let answer = pages.post("/mark-follow-up", &body).await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
        let to = answer.header(header::LOCATION);
        assert_eq!(to, Some("/follow-ups?task=1#view-follow-ups"));
    }

    #[tokio::test]
    async fn every_follow_up_is_shown_with_its_writer_and_its_task() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let page = with_an_end(&pages.read("/follow-ups").await);
            assert!(page.contains("5 Follow-ups to deal with"), "{page}");
            assert!(page.contains("id=\"follow-up-count\">5</span>"), "{page}");
            assert!(page.contains("Dealt with (2)"), "{page}");
            let mut ids: Vec<_> = page.split(" id=\"").skip(1).collect();
            for id in &mut ids {
                *id = id.split_once('"').unwrap().0;
            }
            let count = ids.len();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), count);
            for follow_up in every(&pages).await {
                let id = follow_up.id;
                if follow_up.is_dealt_with {
                    assert!(!page.contains(&format!("id=\"item-{id}\"")), "{page}");
                    continue;
                }
                let shown = item(&page, id);
                let writer = format!("<strong>Worker {}</strong>", follow_up.worker);
                assert!(shown.contains(&writer), "{shown}");
                assert!(shown.contains(&format!(">Task {}: ", follow_up.task)));
                assert!(shown.contains(&format!(" id=\"d{id}-1\"")), "{shown}");
                let pulls = ["41", "42"].map(|number| {
                    let url = format!("https://github.com/corner-shop/shop/pull/{number}");
                    (url, format!("corner-shop/shop#{number}"))
                });
                let is_hers = follow_up.worker == "ada";
                let expected = if is_hers { &pulls[..] } else { &[] };
                assert_eq!(links_outside(shown), expected);
            }
        })
        .await;
    }

    #[tokio::test]
    async fn what_was_dealt_with_is_folded_and_can_be_undone() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let all = every(&pages).await;
            let became = all.iter().find(|each| each.became.is_some()).unwrap();
            let task = became.became.unwrap();
            let page = with_an_end(&pages.read("/follow-ups?dealt-with=shown").await);
            let shown = item(&page, became.id);
            assert!(shown.contains(&format!(">Task {task}</a>")), "{shown}");
            assert!(shown.contains("Undoing that leaves the Task as it is."));
            assert!(shown.contains(">Undo<"), "{shown}");

            mark(&pages, became.id, false).await;
            let link = format!("/follow-ups?add={}", became.id);
            let page = pages.read_in_use(&link).await;
            assert!(
                page.contains(&format!("It became Task {task} before")),
                "{page}"
            );
            assert!(pages.coordinator.task(task).await.is_ok());

            let count = pages.count_of_changes().await;
            let open = all.iter().find(|each| !each.is_dealt_with).unwrap();
            mark(&pages, open.id, true).await;
            mark(&pages, open.id, true).await;
            assert_eq!(pages.count_of_changes().await, count + 1);
            let history = pages.coordinator.history(&HistoryFilter::default()).await;
            let last = history.unwrap().pop().unwrap();
            assert_eq!(last.door, Door::Board);
            assert!(matches!(
                last.change,
                Change::FollowUpMarked {
                    became_task_id: None,
                    ..
                }
            ));

            let task = pages.coordinator.task(open.task).await.unwrap();
            let mut others = task.attachments.iter();
            let other = others.find(|each| each.label != AttachmentLabel::FollowUp);
            for id in [9_999, other.unwrap().id.0] {
                let body = format!("follow_up={id}&is_dealt_with=true&at=");
                let answer = pages.post("/mark-follow-up", &body).await;
                assert_eq!(answer.status, StatusCode::BAD_REQUEST);
                assert!(answer.body.contains(&id.to_string()), "{}", answer.body);
                assert!(answer.body.ends_with("Nothing was changed."));
            }
        })
        .await;
    }

    #[tokio::test]
    async fn the_text_to_copy_names_its_task_and_pull_requests_and_marks_nothing() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let all = every(&pages).await;
            let count = pages.count_of_changes().await;
            let of = |worker: &str| all.iter().find(|each| each.worker == worker).unwrap();
            let path = format!("/follow-up-text?id={}", of("ada").id);
            let answer = pages.ask(Method::GET, &path).await;
            let kind = answer.header(header::CONTENT_TYPE).unwrap();
            assert!(kind.starts_with("text/plain"), "{kind}");
            let nosniff = answer.header(header::X_CONTENT_TYPE_OPTIONS);
            assert_eq!(nosniff, Some("nosniff"));
            let start = "Follow-up 1, written by Worker ada on Task 1: Charge a card only once\n\
                         Pull request of that Task: https://github.com/corner-shop/shop/pull/41\n\
                         Pull request of that Task: https://github.com/corner-shop/shop/pull/42\n\
                         All that the Worker wrote is between the two lines of backticks.\n\n\
                         ```\n## The refund page";
            assert!(answer.body.starts_with(start), "{}", answer.body);
            let end = "so only the page needs to change.\n```\n";
            assert!(answer.body.ends_with(end), "{}", answer.body);
            let path = format!("/follow-up-text?id={}", of("grace").id);
            let answer = pages.ask(Method::GET, &path).await;
            assert!(answer.body.contains("typed[U+200B],"), "{}", answer.body);
            for id in ["9999", "x", ""] {
                let path = format!("/follow-up-text?id={id}");
                let answer = pages.ask(Method::GET, &path).await;
                assert_eq!(answer.status, StatusCode::NOT_FOUND);
            }
            assert_eq!(pages.count_of_changes().await, count);
        })
        .await;
    }

    #[tokio::test]
    async fn an_empty_view_says_so() {
        on_pages(async |pages| {
            let page = pages.read("/follow-ups").await;
            assert!(page.contains("There are no Follow-ups yet"), "{page}");
            assert!(!page.contains("id=\"follow-up-count\""), "{page}");
            assert!(!page.contains("Dealt with ("), "{page}");
        })
        .await;
    }

    #[test]
    fn a_fence_is_longer_than_any_in_the_text() {
        for (text, expected) in [
            ("", 3),
            ("a `b` ``c``", 3),
            ("```\na\n```", 4),
            ("a\n``````", 7),
        ] {
            assert_eq!(fence_around(text), "`".repeat(expected));
        }
    }

    #[tokio::test]
    async fn no_more_are_drawn_than_the_most_but_for_the_one_being_added() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let everything = TaskFilter::default();
            let tasks = pages.coordinator.tasks(&everything).await.unwrap();
            let follow_ups = every(&pages).await.into_iter();
            let mut items: Vec<_> = follow_ups
                .filter_map(|each| Item::of(each, &tasks))
                .collect();
            let (all, last) = (items.len(), items.last().unwrap().id);
            draw_at_most(2, &mut items, |item| item.id == last);
            assert_eq!(items.len(), 3);
            assert_eq!(items[2].id, last);
            let more = more_than(all, &items);
            assert_eq!(more.unwrap(), "There are 4 more, which are not shown.");
            assert_eq!(more_than(3, &items), None);
        })
        .await;
    }

    #[test]
    fn the_heading_counts_what_is_left() {
        let shown = |to_deal_with, dealt_with| Shown {
            to_deal_with,
            open: Vec::new(),
            dealt_with,
            folded: Vec::new(),
            choices: None,
            added: None,
        };
        for (left, done, expected) in [
            (0, 0, "There are no Follow-ups yet"),
            (0, 3, "Every Follow-up is dealt with"),
            (1, 3, "1 Follow-up to deal with"),
            (2, 0, "2 Follow-ups to deal with"),
        ] {
            assert_eq!(how_many(&shown(left, done)), expected);
        }
    }
}
