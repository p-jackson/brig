use std::collections::BTreeMap;

use brig_coordinator::{TaskSummary, Update};
use brig_domain::{TaskFilter, TaskId, TaskState};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::page;
use topcoat::router::request::uri;
use topcoat::runtime::{PrefetchMode, connected, link_attrs};
use topcoat::view::{View, component, emit, live, view};

use crate::address::{
    Address, Filter, View as BoardView, filter_id, fold_id, project_id, pull_request_id, row_id,
    ticket_id,
};
use crate::decisions::only_on_what_there_is;
use crate::links::{pull_request_or_requests, pull_requests, ticket, urls_of};
use crate::page::frame;
use crate::session::{SignedInUpdates, coordinator};
use crate::standing::{Standing, numbered};
use crate::tree::{Branch, indented};

const DEEPEST_INDENT: usize = 6;

#[page("/tasks")]
async fn all_tasks(cx: &Cx) -> Result<impl View> {
    let query = uri(cx).query().unwrap_or_default();
    let address = Address::from_query(BoardView::AllTasks, query);
    only_on_what_there_is(cx, &address).await?;
    let shown = address.clone();
    Ok(view! {
        frame(address: address, list(address: shown))
    })
}

const fn changes_a_task(update: Update) -> bool {
    match update {
        Update::Task(_) | Update::Project | Update::Silence | Update::Status => true,
        Update::Workers
        | Update::Panes
        | Update::Repositories
        | Update::BoardSessions
        | Update::Refusals
        | Update::Leftovers => false,
    }
}

struct Listed {
    tasks: Vec<TaskSummary>,
    projects: Vec<ListedProject>,
    fold_after_days: u32,
}

struct ListedProject {
    name: String,
    oldest: TaskId,
    rows: Vec<Row>,
    folded: Vec<Row>,
}

struct Row {
    id: TaskId,
    depth: usize,
    title: String,
    standing: Standing,
    dependencies: Option<String>,
    worker: Option<String>,
    ticket: Option<String>,
    pull_requests: Vec<String>,
}

impl Listed {
    fn count(&self, filter: Filter) -> usize {
        self.tasks.iter().filter(|task| filter.admits(task)).count()
    }
}

async fn read(cx: &Cx, updates: &SignedInUpdates<'_>, filter: Filter) -> Result<Listed> {
    let coordinator = coordinator(cx);
    let everything = TaskFilter::default();
    let tasks = updates.read(|| coordinator.tasks(&everything));
    let tasks = tasks.await?;
    let states: BTreeMap<_, _> = tasks.iter().map(|task| (task.id, task.state)).collect();
    let row = |Branch { depth, task }| {
        let is_complete = |id| states.get(&id) == Some(&TaskState::Complete);
        let is_said = task.state == TaskState::Blocked || task.depends_on.is_empty();
        Row {
            id: task.id,
            depth: usize::min(depth, DEEPEST_INDENT),
            title: task.title.clone(),
            standing: Standing::of(task, is_complete),
            dependencies: (!is_said).then(|| numbered(&task.depends_on)),
            worker: task.claim.as_ref().map(|claim| claim.worker.clone()),
            ticket: task.ticket.clone(),
            pull_requests: urls_of(&task.pull_requests),
        }
    };
    let mut projects: BTreeMap<&str, Vec<&TaskSummary>> = BTreeMap::new();
    for task in &tasks {
        projects.entry(&task.project).or_default().push(task);
    }
    let projects = projects.into_iter().filter_map(|(name, tasks)| {
        let oldest = tasks.first()?.id;
        let admitted = tasks.into_iter().filter(|task| filter.admits(task));
        let (folded, unfolded): (Vec<_>, Vec<_>) =
            admitted.partition(|task| coordinator.is_folded(task));
        let rows = |tasks: &[_]| indented(tasks).into_iter().map(row).collect::<Vec<_>>();
        let project = ListedProject {
            name: name.to_owned(),
            oldest,
            rows: rows(&unfolded),
            folded: rows(&folded),
        };
        (!project.rows.is_empty() || !project.folded.is_empty()).then_some(project)
    });
    let projects = projects.collect();
    Ok(Listed {
        projects,
        tasks,
        fold_after_days: coordinator.fold_ended_after_days(),
    })
}

#[component]
async fn list(cx: &Cx, address: Address) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        loop {
            let listed = read(cx, &updates, address.filter).await?;
            let token = emit! {
                <h1 class="unseen">"All Tasks"</h1>
                <ul class="filters" aria-label="Filters">
                    for filter in Filter::EVERY {
                        <li>
                            <a
                                id=(filter_id(filter))
                                (link_attrs(cx, address.filtering(filter), PrefetchMode::Never))
                                if filter == address.filter {
                                    aria-current="true"
                                }
                            >
                                (filter.label())
                                " "
                                <span class="count">(listed.count(filter))</span>
                            </a>
                        </li>
                    }
                </ul>
                if listed.tasks.is_empty() {
                    no_tasks_yet()
                } else if listed.projects.is_empty() {
                    <p class="none">"No Task matches this filter."</p>
                }
                for project in &listed.projects {
                    let is_unfolded = address.unfolded.contains(&project.oldest);
                    let fold = fold_id(project.oldest);
                    <section class="project" id=(project_id(project.oldest))>
                        <h2 tabindex="-1">(&project.name)</h2>
                        rows(rows: &project.rows, address: &address)
                        if !project.folded.is_empty() {
                            <h3 class="fold">
                                <a
                                    id=(&fold)
                                    (link_attrs(
                                        cx,
                                        address.turning(project.oldest),
                                        PrefetchMode::Never,
                                    ))
                                    aria-expanded=(if is_unfolded { "true" } else { "false" })
                                >
                                    (counted(project.folded.len(), "Task"))
                                    " ended more than "
                                    (counted(listed.fold_after_days as usize, "day"))
                                    " ago"
                                </a>
                            </h3>
                            if is_unfolded {
                                rows(rows: &project.folded, address: &address)
                            }
                        }
                    </section>
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            updates.wait_for(changes_a_task).await?;
        }
    })
}

#[component]
pub async fn no_tasks_yet(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <p class="none">
            "There are no Tasks yet. Add the first with "
            <code>"brig task add"</code>
            "."
        </p>
    })
}

#[component]
async fn rows(cx: &Cx, rows: &[Row], address: &Address) -> Result<impl View> {
    Ok(view! {
        if !rows.is_empty() {
            <ul class="rows">
                for row in rows {
                    let is_picked = address.picked == Some(row.id);
                    <li data-depth=(row.depth)>
                        <a
                            class="row"
                            id=(row_id(row.id))
                            (link_attrs(cx, address.picking(row.id), PrefetchMode::Never))
                            if is_picked {
                                aria-current="true"
                            }
                        >
                            <span class="number">"#" (row.id.to_string())</span>
                            <span class="title">
                                (&row.title)
                                if let Some(dependencies) = &row.dependencies {
                                    <span class="unseen">", depends on " (dependencies)</span>
                                }
                            </span>
                            <span class="tag" data-tone=(row.standing.tone)>
                                (row.standing.words)
                            </span>
                            <span class="detail">(&row.standing.detail)</span>
                            <span class="worker">(row.worker.as_deref().unwrap_or_default())</span>
                        </a>
                        if row.ticket.is_some() || !row.pull_requests.is_empty() {
                            <p class="leads dim">
                                if let Some(identifier) = &row.ticket {
                                    <span>
                                        "Ticket "
                                        ticket(identifier: identifier, id: ticket_id(row.id))
                                    </span>
                                    " "
                                }
                                if !row.pull_requests.is_empty() {
                                    <span>
                                        (pull_request_or_requests(row.pull_requests.len()))
                                        " "
                                        pull_requests(
                                            urls: &row.pull_requests,
                                            id: pull_request_id(row.id),
                                        )
                                    </span>
                                }
                            </p>
                        }
                    </li>
                }
            </ul>
        }
    })
}

pub fn counted(count: usize, noun: &str) -> String {
    match count {
        1 => format!("1 {noun}"),
        count => format!("{count} {noun}s"),
    }
}

#[cfg(test)]
pub mod tests {
    use std::time::Duration;

    use brig_coordinator::Door;
    use brig_proto::host::edit_task_request::NewDescription;
    use brig_proto::host::{
        AddTasksRequest, CancelTaskRequest, EditTaskRequest, NewTask, TaskKind,
    };

    use crate::server::tests::{Pages, on_pages};

    const DAY: Duration = Duration::from_hours(24);
    pub const MARKUP: &str = "<b>&\"'</b>";
    pub const ESCAPED: &str = "&lt;b&gt;&amp;";

    impl Pages {
        pub async fn create(&self, project: &str) {
            let project = project.parse().unwrap();
            let created = self.coordinator.create_project(&project, Door::Socket);
            created.await.unwrap();
        }

        pub async fn add(&self, project: &str, title: &str, depends_on: &[i64]) -> i64 {
            let task = NewTask {
                project: project.into(),
                kind: TaskKind::Report.into(),
                title: title.into(),
                description: Some(format!("About {title}")),
                depends_on: depends_on.into(),
                ..Default::default()
            };
            let tasks = AddTasksRequest { tasks: vec![task] }.try_into().unwrap();
            let added = self.coordinator.add_tasks(&tasks, Door::Socket).await;
            added.unwrap().ids[0].0
        }

        async fn cancel(&self, id: i64, reason: &str) {
            let reason = Some(reason.into());
            let cancel = CancelTaskRequest { id, reason }.try_into().unwrap();
            let cancelled = self.coordinator.cancel_task(&cancel, Door::Board);
            cancelled.await.unwrap();
        }
    }

    fn listed(page: &str) -> Vec<(usize, i64)> {
        let rows = page.split("<li data-depth=\"").skip(1);
        let rows = rows.map(|row| {
            let (depth, row) = row.split_once('"').unwrap();
            let (_, id) = row.split_once("id=\"task-").unwrap();
            let (id, _) = id.split_once('"').unwrap();
            (depth.parse().unwrap(), id.parse().unwrap())
        });
        rows.collect()
    }

    pub fn part<'a>(page: &'a str, start: &str, end: &str) -> &'a str {
        let (_, part) = page.split_once(start).unwrap();
        part.split_once(end).unwrap().0
    }

    pub fn panel(page: &str) -> &str {
        part(page, "<aside", "</aside>")
    }

    #[tokio::test]
    async fn an_empty_board_says_how_to_add_a_task() {
        on_pages(async |pages| {
            let page = pages.read("/tasks").await;
            assert!(page.contains("There are no Tasks yet."), "{page}");
            assert!(page.contains("<code>brig task add</code>"), "{page}");
            assert!(panel(&page).contains("Pick a Task to see it here."));
            pages.create("web").await;
            pages.add("web", "Look", &[]).await;
            let page = pages.read("/tasks?filter=complete").await;
            assert!(page.contains("No Task matches this filter."), "{page}");
            assert!(!page.contains("There are no Tasks yet."), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn tasks_are_grouped_by_project_and_indented_under_what_they_depend_on() {
        on_pages(async |pages| {
            pages.create("web").await;
            pages.create("api").await;
            let first = pages.add("web", "First", &[]).await;
            let alone = pages.add("api", "Alone", &[]).await;
            let second = pages.add("web", "Second", &[]).await;
            let under = pages.add("web", "Under", &[first]).await;
            let under_both = pages.add("web", "Under both", &[first, under]).await;
            let page = pages.read("/tasks").await;
            let rows = [
                (0, alone),
                (0, first),
                (1, under),
                (2, under_both),
                (0, second),
            ];
            assert_eq!(listed(&page), rows);
            assert!(
                page.find("<h2 tabindex=\"-1\">api</h2>")
                    < page.find("<h2 tabindex=\"-1\">web</h2>")
            );
            assert!(page.contains("after #1, #4"), "{page}");
            let blocked = pages.read("/tasks?filter=blocked").await;
            assert_eq!(listed(&blocked), [(0, under), (1, under_both)]);
            assert!(
                !blocked.contains("<h2 tabindex=\"-1\">api</h2>"),
                "{blocked}"
            );
        })
        .await;
    }

    #[tokio::test]
    async fn an_indent_stops_getting_deeper() {
        on_pages(async |pages| {
            pages.create("web").await;
            let mut above = Vec::new();
            for _ in 0..9 {
                above = vec![pages.add("web", "Next", &above).await];
            }
            let depths = listed(&pages.read("/tasks").await).into_iter();
            let depths: Vec<_> = depths.map(|(depth, _)| depth).collect();
            assert_eq!(depths, [0, 1, 2, 3, 4, 5, 6, 6, 6]);
        })
        .await;
    }

    #[tokio::test]
    async fn an_ended_task_folds_away_and_still_counts() {
        on_pages(async |pages| {
            pages.create("web").await;
            let ended = pages.add("web", "Ended", &[]).await;
            let waits = pages.add("web", "Waits", &[ended]).await;
            pages.cancel(ended, "No").await;
            pages.time.pass(14 * DAY);
            let page = pages.read("/tasks").await;
            assert_eq!(listed(&page), [(0, ended), (1, waits)]);
            assert!(!page.contains("aria-expanded"), "{page}");

            pages.time.pass(Duration::from_millis(1));
            let page = pages.read("/tasks").await;
            assert_eq!(listed(&page), [(0, waits)]);
            assert!(page.contains("aria-expanded=\"false\""), "{page}");
            assert!(
                page.contains("1 Task ended more than 14 days ago"),
                "{page}"
            );
            assert!(page.contains("by cancelled #1"), "{page}");
            assert!(
                page.contains("All <span class=\"count\">2</span>"),
                "{page}"
            );

            let picked = pages.read("/tasks?task=1").await;
            assert_eq!(listed(&picked), [(0, waits)]);
            assert!(panel(&picked).contains("Ended"), "{picked}");

            let unfolded = pages.read("/tasks?unfolded=1").await;
            assert_eq!(listed(&unfolded), [(0, waits), (0, ended)]);
            assert!(unfolded.contains("aria-expanded=\"true\""), "{unfolded}");
            let ready = pages.read("/tasks?filter=ready&unfolded=1").await;
            assert_eq!(listed(&ready), []);
            assert!(!ready.contains("aria-expanded"), "{ready}");
        })
        .await;
    }

    #[tokio::test]
    async fn the_panel_shows_the_picked_task_and_what_was_done_to_it() {
        on_pages(async |pages| {
            pages.create("web").await;
            let first = pages.add("web", "First", &[]).await;
            let picked = pages.add("web", "Picked", &[first]).await;
            let next = pages.add("web", "Next", &[picked]).await;
            let edit = EditTaskRequest {
                id: picked,
                new_description: Some(NewDescription::Description("Other words".into())),
                ..Default::default()
            };
            let edit = edit.try_into().unwrap();
            let edited = pages.coordinator.edit_task(&edit, Door::Socket);
            edited.await.unwrap();
            let page = pages.read(&format!("/tasks?task={picked}")).await;
            let shown = panel(&page);
            let depends_on = part(shown, "id=\"depends-on\"", "</ul>");
            assert!(depends_on.contains(&format!("/tasks?task={first}#panel")));
            assert!(depends_on.contains("Ready: for any Worker"), "{shown}");
            let holds_up = part(shown, "id=\"holds-up\"", "</ul>");
            assert!(holds_up.contains(&format!("/tasks?task={next}#panel")));
            let history = part(shown, "class=\"history\"", "</ol>");
            assert!(history.contains("Added to Project web: Picked"), "{shown}");
            for expected in ["About Picked", "Other words", "through the socket"] {
                assert!(history.contains(expected), "{shown}");
            }
            assert!(history.contains("datetime=\"1970-01-01T00:00:00Z\""));

            pages.cancel(picked, "Not now").await;
            let page = pages.read(&format!("/tasks?task={picked}")).await;
            let shown = panel(&page);
            for expected in ["Cancelled: Not now", "on the board", "Holds up"] {
                assert!(shown.contains(expected), "{shown}");
            }
        })
        .await;
    }

    #[tokio::test]
    async fn a_task_there_is_not_is_said_to_be_missing() {
        on_pages(async |pages| {
            let page = pages.read("/tasks?task=99").await;
            assert!(panel(&page).contains("There is no Task 99."), "{page}");
            let page = pages.read("/tasks?task=x&filter=y&unfolded=z").await;
            assert!(panel(&page).contains("Pick a Task to see it here."));
        })
        .await;
    }

    #[tokio::test]
    async fn what_the_host_side_wrote_is_never_markup() {
        on_pages(async |pages| {
            pages.create("web").await;
            let task = pages.add("web", &format!("One {MARKUP}"), &[]).await;
            pages.add("web", &format!("Two {MARKUP}"), &[task]).await;
            let edit = EditTaskRequest {
                id: task,
                title: Some(format!("Three {MARKUP}")),
                ..Default::default()
            };
            let edit = edit.try_into().unwrap();
            let edited = pages.coordinator.edit_task(&edit, Door::Socket);
            edited.await.unwrap();
            pages.cancel(task, &format!("Four {MARKUP}")).await;
            for path in ["/tasks?task=1", "/tasks?task=2"] {
                let page = pages.read(path).await;
                assert!(!page.contains("<b>"), "{page}");
                assert!(page.contains(&format!("Three {ESCAPED}")), "{page}");
            }
            let page = pages.read("/tasks?task=1").await;
            for text in ["One", "Four", "About One"] {
                assert!(page.contains(&format!("{text} {ESCAPED}")), "{page}");
            }
        })
        .await;
    }
}
