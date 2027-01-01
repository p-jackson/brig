use std::collections::BTreeMap;

use brig_coordinator::{Attachment, Task};
use brig_domain::{AttachmentId, AttachmentLabel, RenderedMarkdown, TaskId, summary_line};
use tokio::task::spawn_blocking;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, link_attrs};
use topcoat::view::{Unescaped, View, component, view};

use crate::address::{Address, PANEL, View as BoardView, attachment_id, follow_up_id};
use crate::panel::close;
use crate::results::{Moves, Results, change_of, grouped, marks};
use crate::session::{SignedInUpdates, coordinator};

const PREVIOUS: &str = "previous-attachment";
const NEXT: &str = "next-attachment";

#[derive(Default)]
pub struct Texts {
    summary_lines: BTreeMap<AttachmentId, String>,
    document: Option<RenderedMarkdown>,
}

impl Texts {
    pub async fn read_openings(
        &mut self,
        cx: &Cx,
        updates: &SignedInUpdates<'_>,
        task: TaskId,
    ) -> Result<()> {
        let last = self.summary_lines.last_key_value().map(|(id, _)| *id);
        let openings = updates.read(|| coordinator(cx).openings_of_attachments(task, last));
        let openings = openings.await?.into_iter();
        let summary_lines = openings.map(|(id, opening)| (id, summary_line(&opening)));
        self.summary_lines.extend(summary_lines);
        Ok(())
    }

    pub async fn read_document(
        &mut self,
        cx: &Cx,
        updates: &SignedInUpdates<'_>,
        attachment: AttachmentId,
    ) -> Result<()> {
        if self.document.is_none() {
            let read = updates.read(|| coordinator(cx).attachment(attachment));
            let (_, text) = read.await?;
            self.document = Some(spawn_blocking(move || RenderedMarkdown::of(&text)).await?);
        }
        Ok(())
    }

    pub fn listed(&self, task: &Task, moves: &Moves) -> Vec<Listed> {
        let groups = grouped(task, moves).into_iter();
        let listed = groups.map(|group| Listed {
            change: group.change.map(Into::into),
            is_in_the_plan: group.is_in_the_plan,
            entries: group
                .attachments
                .into_iter()
                .map(|attachment| Entry {
                    id: attachment.id,
                    label: in_words(attachment.label),
                    summary_line: self.summary_lines.get(&attachment.id).cloned(),
                    writer: writer_of(attachment),
                    results: Results::of(task, attachment.id, moves),
                })
                .collect(),
        });
        listed.collect()
    }

    pub fn is_as_written(&self) -> bool {
        let document = self.document.as_ref();
        document.is_some_and(RenderedMarkdown::is_as_written)
    }

    pub fn document(&self) -> Unescaped<String> {
        let document = self.document.as_ref();
        let html = document.map_or("", RenderedMarkdown::as_str);
        Unescaped::new_unchecked(html.to_owned())
    }
}

#[derive(PartialEq)]
pub struct Listed {
    change: Option<String>,
    is_in_the_plan: bool,
    entries: Vec<Entry>,
}

#[derive(PartialEq)]
struct Entry {
    id: AttachmentId,
    label: &'static str,
    summary_line: Option<String>,
    writer: String,
    results: Option<Results>,
}

#[derive(PartialEq)]
pub struct Document {
    task: TaskId,
    title: String,
    attachment: Attachment,
    change: Option<String>,
    results: Option<Results>,
    number: usize,
    count: usize,
    previous: Option<AttachmentId>,
    next: Option<AttachmentId>,
    place_in_list: Option<String>,
}

impl Document {
    pub fn of(
        task: Task,
        moves: &Moves,
        opened: AttachmentId,
        place_in_list: Option<String>,
    ) -> Option<Self> {
        let groups = grouped(&task, moves).into_iter();
        let attachments: Vec<_> = groups.flat_map(|group| group.attachments).collect();
        let at = attachments.iter().position(|each| each.id == opened)?;
        let id_at = |at: usize| attachments.get(at).map(|each| each.id);
        let attachment = Attachment::clone(attachments.get(at)?);
        Some(Self {
            change: change_of(&attachment, moves).map(Into::into),
            results: Results::of(&task, opened, moves),
            task: task.summary.id,
            number: at + 1,
            count: attachments.len(),
            previous: at.checked_sub(1).and_then(id_at),
            next: id_at(at + 1),
            attachment,
            place_in_list,
            title: task.summary.title,
        })
    }
}

fn writer_of(attachment: &Attachment) -> String {
    match &attachment.worker {
        Some(worker) => format!("Worker {worker}"),
        None => "the host side".into(),
    }
}

const fn in_words(label: AttachmentLabel) -> &'static str {
    match label {
        AttachmentLabel::Plan => "Plan",
        AttachmentLabel::Report => "Report",
        AttachmentLabel::FollowUp => "Follow-up",
        AttachmentLabel::Guidance => "Guidance",
        AttachmentLabel::Evidence => "Evidence",
        AttachmentLabel::Checks => "Checks",
        AttachmentLabel::SelfReview => "Self-review",
        AttachmentLabel::VerdictReasons => "Verdict reasons",
        AttachmentLabel::Feedback => "Feedback",
    }
}

#[component]
pub async fn list_of_attachments(
    cx: &Cx,
    attachments: &[Listed],
    address: &Address,
) -> Result<impl View> {
    let is_grouped = attachments.iter().any(|group| group.change.is_some());
    Ok(view! {
        if !attachments.is_empty() {
            <h3>"Attachments"</h3>
            <div id="attachments">
                for group in attachments {
                    if is_grouped {
                        <h4 id=(group_id(group))>
                            if let Some(change) = &group.change {
                                "Change "
                                <code>(change)</code>
                                if !group.is_in_the_plan {
                                    <span class="dim">" not in the plan any more"</span>
                                }
                            } else {
                                "The whole Task"
                            }
                        </h4>
                    }
                    <ul id=(format!("{}.list", group_id(group)))>
                        for entry in &group.entries {
                            entry_of_the_list(entry: entry, address: address)
                        }
                    </ul>
                }
            </div>
        }
    })
}

fn group_id(group: &Listed) -> String {
    match &group.change {
        Some(change) => format!("attachments-of-change-{change}"),
        None => "attachments-of-the-task".into(),
    }
}

#[component]
async fn entry_of_the_list(cx: &Cx, entry: &Entry, address: &Address) -> Result<impl View> {
    let results = entry.results.as_ref();
    let is_past = results.is_some_and(|results| !results.count());
    Ok(view! {
        <li id=(format!("listed-{}", entry.id))>
            <a
                id=(attachment_id(entry.id))
                if is_past {
                    class="past"
                }
                (link_attrs(cx, address.opening(entry.id, PANEL), PrefetchMode::Never))
            >
                <span class="label">(entry.label)</span>
                " "
                <span class="summary">(entry.summary_line.as_deref().unwrap_or_default())</span>
                " "
                <span class="writer">"by " (&entry.writer)</span>
                if let Some(results) = results {
                    " "
                    marks(results: results)
                }
            </a>
        </li>
    })
}

#[component]
pub async fn document(
    cx: &Cx,
    document: &Document,
    html: Unescaped<String>,
    is_as_written: bool,
    address: &Address,
) -> Result<impl View> {
    let Document {
        task,
        title,
        attachment,
        change,
        results,
        number,
        count,
        previous,
        next,
        place_in_list,
    } = document;
    let writer = writer_of(attachment);
    let in_follow_ups =
        address.view == BoardView::FollowUps && attachment.label == AttachmentLabel::FollowUp;
    let in_follow_ups = in_follow_ups.then(|| follow_up_id(attachment.id));
    let place = place_in_list.clone().or(in_follow_ups);
    Ok(view! {
        <div class="reader">
            <nav aria-label="Attachments">
                back(task: *task, to: attachment_id(attachment.id), address: address)
                step(id: PREVIOUS, words: "Previous", to: *previous, address: address)
                step(id: NEXT, words: "Next", to: *next, address: address)
                <span class="dim">(number.to_string()) " of " (count.to_string())</span>
                close(address: address, place: place.as_deref())
            </nav>
            <p>"Written by " <strong>(&writer)</strong></p>
        </div>
        <p class="dim">
            "Attachment "
            (attachment.id.to_string())
            " on Task "
            (task.to_string())
            ": "
            (title)
        </p>
        <h2>(in_words(attachment.label))</h2>
        if let Some(change) = change {
            <p class="about">"About Change " <code>(change)</code></p>
        }
        if let Some(results) = results {
            <p class="about">(&writer) " says: " marks(results: results)</p>
        }
        if is_as_written {
            <p class="hint">
                "This document is too long or too deeply nested to lay out, so this is its text as \
                 it was written."
            </p>
        }
        <article
            class="document"
            aria-label=(format!("Written by {writer}"))
            if attachment.worker.is_some() {
                data-untrusted=""
            }
            if is_as_written {
                data-as-written=""
            }
        >
            (html)
        </article>
    })
}

#[component]
pub async fn no_attachment(
    cx: &Cx,
    task: TaskId,
    attachment: AttachmentId,
    place_in_list: Option<&str>,
    address: &Address,
) -> Result<impl View> {
    Ok(view! {
        <div class="reader">
            <nav aria-label="Attachments">
                back(task: task, to: PANEL.into(), address: address)
                close(address: address, place: place_in_list)
            </nav>
        </div>
        <p class="hint">
            "There is no Attachment "
            (attachment.to_string())
            " on Task "
            (task.to_string())
            "."
        </p>
    })
}

#[component]
async fn back(cx: &Cx, task: TaskId, to: String, address: &Address) -> Result<impl View> {
    Ok(view! {
        <a (link_attrs(cx, address.leaving(&to), PrefetchMode::Never))>
            "Back to Task "
            (task.to_string())
        </a>
    })
}

#[component]
async fn step(
    cx: &Cx,
    id: &'static str,
    words: &'static str,
    to: Option<AttachmentId>,
    address: &Address,
) -> Result<impl View> {
    Ok(view! {
        if let Some(to) = to {
            <a id=(id) (link_attrs(cx, address.opening(to, id), PrefetchMode::Never))>(words)</a>
        } else {
            <a id=(id) aria-disabled="true" tabindex="-1">(words)</a>
        }
    })
}

#[cfg(test)]
mod tests {
    use brig_coordinator::Door;
    use brig_domain::NewGuidance;
    use brig_proto::host::AddGuidanceRequest;

    use crate::all_tasks::tests::{ESCAPED, MARKUP, panel, part};
    use crate::server::tests::{Pages, on_pages};

    impl Pages {
        async fn guide(&self, id: i64, text: &str) -> i64 {
            let text = text.into();
            let request = AddGuidanceRequest { id, text };
            let guidance = NewGuidance::checked(request, 1 << 20).unwrap();
            let added = self.coordinator.add_guidance(&guidance, Door::Socket);
            added.await.unwrap().0
        }
    }

    #[tokio::test]
    async fn the_panel_lists_the_attachments_of_the_picked_task_only() {
        on_pages(async |pages| {
            pages.create("web").await;
            let task = pages.add("web", "One", &[]).await;
            let other = pages.add("web", "Two", &[]).await;
            let page = pages.read(&format!("/tasks?task={task}")).await;
            assert!(!panel(&page).contains("Attachments"), "{page}");

            let text = format!("# A\n\n- *First* {MARKUP}\n- More");
            let first = pages.guide(task, &text).await;
            let second = pages.guide(task, &"long ".repeat(100)).await;
            pages.guide(other, "- Elsewhere").await;
            let page = pages.read(&format!("/tasks?task={task}")).await;
            let listed = part(&page, "<ul id=\"attachments-of-the-task.list\">", "</ul>");
            assert_eq!(listed.matches("<li ").count(), 2, "{listed}");
            for expected in [
                &format!("href=\"/tasks?task={task}&amp;attachment={first}#panel\""),
                &format!("id=\"attachment-{second}\""),
                "Guidance",
                &format!("First {ESCAPED}"),
                "by the host side",
                "long…",
            ] {
                assert!(listed.contains(expected), "{expected}: {listed}");
            }
            for left_out in ["<b>", "More", "Elsewhere"] {
                assert!(!page.contains(left_out), "{page}");
            }
        })
        .await;
    }

    #[tokio::test]
    async fn an_opened_attachment_takes_the_place_of_the_overview() {
        on_pages(async |pages| {
            pages.create("web").await;
            let task = pages.add("web", "One", &[]).await;
            let mut ids = Vec::new();
            for text in [
                "- One".to_owned(),
                format!("## Two\n\n{MARKUP}"),
                "Three".into(),
            ] {
                ids.push(pages.guide(task, &text).await);
            }
            let at = |id| format!("/tasks?task={task}&attachment={id}");
            let page = pages.read(&at(ids[1])).await;
            let shown = panel(&page);
            let document = part(shown, "<article", "</article>");
            assert!(
                document.contains("<h4 id=\"d1\">Two</h4><p id=\"d2\">&lt;b&gt;"),
                "{document}"
            );
            assert!(!document.contains("data-untrusted"), "{document}");
            for expected in [
                "Written by <strong>the host side</strong>",
                "2 of 3",
                &format!("{}#previous-attachment", at(ids[0])).replace('&', "&amp;"),
                &format!("{}#next-attachment", at(ids[2])).replace('&', "&amp;"),
                &format!("href=\"/tasks?task={task}#attachment-{}\"", ids[1]),
                &format!("data-shown=\"{task}/{}\"", ids[1]),
                &format!("href=\"/tasks#task-{task}\""),
            ] {
                assert!(page.contains(expected), "{expected}: {shown}");
            }
            assert!(!shown.contains("History"), "{shown}");
            for (id, missing) in [(ids[0], "Previous"), (ids[2], "Next")] {
                let page = pages.read(&at(id)).await;
                let expected = format!("aria-disabled=\"true\" tabindex=\"-1\">{missing}</a>");
                assert!(page.contains(&expected), "{page}");
                assert_eq!(page.matches("aria-disabled").count(), 1, "{page}");
            }
        })
        .await;
    }

    #[tokio::test]
    async fn an_attachment_of_another_task_is_no_more_there_than_a_missing_one() {
        on_pages(async |pages| {
            pages.create("web").await;
            let task = pages.add("web", "One", &[]).await;
            let other = pages.add("web", "Two", &[]).await;
            let elsewhere = pages.guide(other, "- Elsewhere").await;
            for id in [elsewhere, 99, 0, -1] {
                let page = pages
                    .read(&format!("/tasks?task={task}&attachment={id}"))
                    .await;
                let expected = format!("There is no Attachment {id} on Task {task}.");
                assert!(panel(&page).contains(&expected), "{page}");
                let back = format!("href=\"/tasks?task={task}#panel\"");
                assert!(panel(&page).contains(&back), "{page}");
                assert!(!page.contains("Elsewhere"), "{page}");
            }
            let page = pages.read("/tasks?task=99&attachment=1").await;
            assert!(panel(&page).contains("There is no Task 99."), "{page}");
        })
        .await;
    }
}
