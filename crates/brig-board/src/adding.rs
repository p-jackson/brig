use brig_coordinator::{Change, ChangeError, Door};
use brig_domain::{
    AttachmentId, HistoryFilter, LONGEST_DESCRIPTION, Malformed, NewTasks, Priority, TaskId,
    TaskKind, with_hidden_shown,
};
use brig_proto::host::{self, AddTasksRequest};
use serde::{Deserialize, Deserializer};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::see_other;
use topcoat::router::response::{IntoResponse, Response};
use topcoat::router::{StatusCode, route};
use topcoat::runtime::{PrefetchMode, link_attrs};
use topcoat::view::{View, component, view};

use crate::address::{ADD, Address, View as BoardView, open_id, title_id};
use crate::all_tasks::counted;
use crate::decisions::{NOT_THIS_BOX, sends};
use crate::follow_ups::{Item, Standing};
use crate::seal::seal_of;
use crate::session::{SignedInUpdates, coordinator, logged};

const BECOMES_YOURS: &str = "Every Worker on the Project may read it as your own words";
const MOST_LINES: usize = 2_000;
const PICK_A_KIND: &str = "Pick a Task Kind first. Nothing was added.";
const PICK_A_PROJECT: &str = "Pick a Project first. Nothing was added.";
const PICK_A_REPOSITORY: &str = "The Repository that was picked is not registered any more. Pick another, or none. Nothing was \
     added.";

#[derive(Deserialize)]
struct Sent {
    follow_up: i64,
    seal: Option<String>,
    title: String,
    description: String,
    project: Option<String>,
    #[serde(default, deserialize_with = "even_if_empty")]
    repository: Option<String>,
    kind: Option<String>,
    priority: String,
    at: String,
}

fn even_if_empty<'de, D: Deserializer<'de>>(sent: D) -> Result<Option<String>, D::Error> {
    String::deserialize(sent).map(Some)
}

impl Sent {
    fn checked(self) -> Result<NewTasks, String> {
        let description = self.description.replace("\r\n", "\n");
        for (name, text) in [("title", &self.title), ("description", &description)] {
            if let Some((character, line)) = first_hidden(text) {
                return Err(format!(
                    "`{name}` has a character that is not drawn, {character}, on line {line}. This \
                     form takes none, because its text came from a Worker. Take it out. If your \
                     words need it, as a joined emoji and some languages do, add the Task with \
                     `brig task add --follow-up {}`. Nothing was added.",
                    self.follow_up
                ));
            }
        }
        let kind = self.kind.and_then(|kind| kind.parse::<TaskKind>().ok());
        let kind = kind.ok_or(PICK_A_KIND)?;
        let project = self.project.ok_or(PICK_A_PROJECT)?;
        let repository = self.repository.ok_or(PICK_A_REPOSITORY)?;
        let priority = self.priority.parse::<Priority>();
        let priority = priority.map_err(|error| format!("{error}. Nothing was added."))?;
        let bytes = description.len();
        let task = host::NewTask {
            project,
            kind: host::TaskKind::from(kind).into(),
            repository: Some(repository).filter(|name| !name.is_empty()),
            title: self.title,
            description: Some(description),
            priority: Some(host::Priority::from(priority).into()),
            follow_up: Some(self.follow_up),
            ..Default::default()
        };
        let request = AddTasksRequest { tasks: vec![task] };
        NewTasks::try_from(request).map_err(|malformed| match malformed {
            Malformed::Description if bytes > LONGEST_DESCRIPTION => {
                format!("{malformed}, and this one holds {bytes}. Nothing was added.")
            }
            malformed => format!("{malformed}. Nothing was added."),
        })
    }
}

fn first_hidden(text: &str) -> Option<(String, usize)> {
    for (line, number) in text.split('\n').zip(1..) {
        let shown = with_hidden_shown(line);
        if shown == line {
            continue;
        }
        let same = line.chars().zip(shown.chars());
        let same = same.take_while(|(written, shown)| written == shown);
        let written_out = shown.chars().skip(same.count());
        let mut character: String = written_out.take_while(|&each| each != ']').collect();
        character.push(']');
        return Some((character, number));
    }
    None
}

#[route(POST "/add-task")]
async fn add_task(cx: &Cx, Form(sent): Form<Sent>) -> Result<Response> {
    let id = AttachmentId(sent.follow_up);
    let address = Address::from_link(&sent.at);
    let address = address.unwrap_or(Address::of(BoardView::FollowUps));
    if sent.seal != Some(seal(cx, id)) {
        return (StatusCode::CONFLICT, NOT_THIS_BOX).into_response(cx);
    }
    let tasks = match sent.checked() {
        Ok(tasks) => tasks,
        Err(words) => return (StatusCode::BAD_REQUEST, words).into_response(cx),
    };
    let coordinator = coordinator(cx).clone();
    let added = tokio::spawn(async move { coordinator.add_tasks(&tasks, Door::Board).await });
    match added.await? {
        Ok(_) => see_other(address.added(id)).into_response(cx),
        Err(ChangeError::FollowUpDealtWith(_)) => see_other(address.adding(id)).into_response(cx),
        Err(error @ ChangeError::Store(_)) => Ok(logged(Err(error))?),
        Err(error) => {
            let words = format!("{error}. Nothing was added.");
            (StatusCode::BAD_REQUEST, words).into_response(cx)
        }
    }
}

fn seal(cx: &Cx, follow_up: AttachmentId) -> String {
    seal_of(cx, ADD, TaskId(0), follow_up)
}

#[derive(PartialEq)]
pub struct Choices {
    pub of: AttachmentId,
    description: String,
    is_written_out: bool,
    projects: Vec<Choice>,
    repositories: Vec<Choice>,
    became_before: Vec<TaskId>,
}

#[derive(PartialEq)]
struct Choice {
    value: String,
    words: String,
}

impl Choice {
    fn new(value: impl Into<String>, words: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            words: words.into(),
        }
    }
}

impl Choices {
    pub async fn read(cx: &Cx, updates: &SignedInUpdates<'_>, item: &Item) -> Result<Self> {
        let coordinator = coordinator(cx);
        let (_, text) = updates.read(|| coordinator.attachment(item.id)).await?;
        let description = with_hidden_shown(&text);
        let projects = updates.read(|| coordinator.projects()).await?.into_iter();
        let projects = projects.map(|project| Choice::new(&project.name, &project.name));
        let registered = updates.read(|| coordinator.repositories()).await?;
        let mut repositories = vec![Choice::new("", "none")];
        for repository in registered {
            let words = match repository.github {
                Some(_) => repository.name.clone(),
                None => format!("{}, for reports only", repository.name),
            };
            repositories.push(Choice::new(repository.name, words));
        }
        if let Some(name) = &item.repository
            && !repositories.iter().any(|choice| choice.value == *name)
        {
            let words = format!("{name}, which is not registered any more");
            repositories.push(Choice::new(name, words));
        }
        let of_its_task = HistoryFilter {
            task: Some(item.task),
            ..HistoryFilter::default()
        };
        let history = updates.read(|| coordinator.history(&of_its_task)).await?;
        let became = history.into_iter().filter_map(|entry| match entry.change {
            Change::FollowUpMarked {
                follow_up_id,
                became_task_id,
                ..
            } if follow_up_id == item.id.0 => became_task_id.map(TaskId),
            _ => None,
        });
        Ok(Self {
            of: item.id,
            is_written_out: description != text,
            description,
            projects: projects.collect(),
            repositories,
            became_before: became.collect(),
        })
    }
}

fn form_id(follow_up: AttachmentId) -> String {
    format!("{ADD}-{follow_up}")
}

fn field_id(follow_up: AttachmentId, name: &str) -> String {
    format!("{ADD}-{follow_up}-{name}")
}

fn box_name(follow_up: AttachmentId) -> String {
    format!("{} for Follow-up {follow_up}", form_id(follow_up))
}

pub fn opener_id(follow_up: AttachmentId) -> String {
    open_id(&form_id(follow_up))
}

pub fn why_no_form(item: &Item) -> Option<String> {
    if item.bytes > LONGEST_DESCRIPTION as u64 {
        return Some(format!(
            "The text is {} bytes long, and the description of a Task holds at most \
             {LONGEST_DESCRIPTION}. So it cannot be added as it is, and no form is offered here.",
            item.bytes
        ));
    }
    let lines = item.lines.filter(|&lines| lines > MOST_LINES)?;
    Some(format!(
        "The text has {lines} lines, and the form here takes at most {MOST_LINES}: more would \
         make the browser hang. So no form is offered here."
    ))
}

#[component]
pub async fn no_form(cx: &Cx, item: &Item, why: &str) -> Result<impl View> {
    Ok(view! {
        <div class="no-form" id=(field_id(item.id, "no-form"))>
            <p>
                (why)
                " You can add a Task from it in a terminal, with the description in a file:"
            </p>
            <p>
                <code>
                    "brig task add --follow-up "
                    (item.id.to_string())
                    " --project "
                    (&item.project)
                    if let Some(repository) = &item.repository {
                        " --repo "
                        (repository)
                    }
                    " --kind "
                    <var>"kind"</var>
                    " --title "
                    <var>"title"</var>
                    " --description-file "
                    <var>"file"</var>
                </code>
            </p>
            <p>
                <code>"brig task attachment " (item.id.to_string())</code>
                " prints the text. What you put in the file counts as your own words, and every \
                 Worker on the Project may read it."
            </p>
        </div>
    })
}

#[component]
pub async fn offer(cx: &Cx, follow_up: AttachmentId, address: &Address) -> Result<impl View> {
    Ok(view! {
        <a
            class="button"
            id=(opener_id(follow_up))
            data-opens=(box_name(follow_up))
            (link_attrs(cx, address.adding(follow_up), PrefetchMode::Never))
        >
            "Add as Task\u{2026}"
            <span class="unseen">" Follow-up " (follow_up.to_string())</span>
            <span class="kept" hidden="">" What you wrote is kept"</span>
        </a>
    })
}

fn why_not(standing: Standing) -> Option<String> {
    match standing {
        Standing::Open => None,
        Standing::DealtWith => Some(
            "This Follow-up is marked as dealt with. Nothing was added from this box. To add a Task \
             from it, undo that first."
                .into(),
        ),
        Standing::Became(task) => Some(format!(
            "This Follow-up has become Task {task} already. What is written here is not in that \
             Task unless you sent it. To add another Task from it, undo that first."
        )),
    }
}

#[component]
pub async fn form(cx: &Cx, item: &Item, choices: &Choices, address: &Address) -> Result<impl View> {
    let id = form_id(item.id);
    let why = why_not(item.standing);
    let is_current = why.is_none();
    let changed = field_id(item.id, "changed");
    Ok(view! {
        <section class="decision" aria-label=(format!("A new Task from Follow-up {}", item.id))>
            <form
                method="post"
                action="/add-task"
                id=(&id)
                data-box=(box_name(item.id))
                autocomplete="off"
            >
                <input type="hidden" name="seal" value=(seal(cx, item.id))>
                <input type="hidden" name="follow_up" value=(item.id.to_string())>
                <input type="hidden" name="at" value=(address.not_adding(address.view.id()))>
                <div class="changed" id=(&changed) role="alert">
                    if let Some(why) = &why {
                        <p>(why)</p>
                    }
                </div>
                if is_current {
                    <p class="unopened" id=(field_id(item.id, "unopened"))>
                        "You did not open this box by a press in this page, or you left it with the \
                         browser's own Back or Forward. Nothing can be sent from it. Press Back \
                         below and open it again."
                    </p>
                    if !choices.became_before.is_empty() {
                        <p class="trouble" id=(field_id(item.id, "before"))>
                            "It became "
                            (numbered(&choices.became_before))
                            " before, and that was undone. This adds another."
                        </p>
                    }
                }
                fields(item: item, choices: choices)
                whose_words(item: item, choices: choices)
                <p class="choice">
                    sends(
                        name: "Add the Task",
                        is_current: is_current,
                        short: Some(BECOMES_YOURS.to_owned()),
                    )
                    " "
                    <a
                        class="button"
                        id=(field_id(item.id, "back"))
                        (link_attrs(
                            cx,
                            address.not_adding(&opener_id(item.id)),
                            PrefetchMode::Never,
                        ))
                    >
                        "Back"
                    </a>
                </p>
            </form>
        </section>
    })
}

#[component]
async fn fields(cx: &Cx, item: &Item, choices: &Choices) -> Result<impl View> {
    let kinds = [
        Choice::new("", "Pick one"),
        Choice::new(TaskKind::PullRequest.as_str(), "pull request"),
        Choice::new(TaskKind::Report.as_str(), "report"),
    ];
    let priorities = Priority::WORDS.iter();
    let priorities: Vec<_> = priorities.map(|&word| Choice::new(word, word)).collect();
    let repository = item.repository.as_deref().unwrap_or_default();
    let normal = Priority::default().as_str();
    Ok(view! {
        <label for=(title_id(item.id))>"Title"</label>
        <input
            type="text"
            id=(title_id(item.id))
            name="title"
            autocomplete="off"
            placeholder="What should be done?"
            aria-describedby=(field_id(item.id, "changed"))
        >
        <div class="fields-in-line">
            pick(
                id: field_id(item.id, "kind"),
                name: "kind",
                label: "Task Kind",
                choices: &kinds,
                picked: "",
            )
            pick(
                id: field_id(item.id, "priority"),
                name: "priority",
                label: "Priority",
                choices: &priorities,
                picked: normal,
            )
            pick(
                id: field_id(item.id, "project"),
                name: "project",
                label: "Project",
                choices: &choices.projects,
                picked: &item.project,
            )
            pick(
                id: field_id(item.id, "repository"),
                name: "repository",
                label: "Repository",
                choices: &choices.repositories,
                picked: repository,
            )
        </div>
        <label for=(field_id(item.id, "description"))>"Description"</label>
        <textarea
            id=(field_id(item.id, "description"))
            name="description"
            rows="8"
            spellcheck="false"
            aria-describedby=(field_id(item.id, "whose"))
        >
            "\n"
            (&choices.description)
        </textarea>
    })
}

#[component]
async fn whose_words(cx: &Cx, item: &Item, choices: &Choices) -> Result<impl View> {
    let lines = choices.description.lines().count();
    let bytes = choices.description.len();
    Ok(view! {
        <div id=(field_id(item.id, "whose"))>
            <p class="dim">
                "The Worker's text is "
                (counted(lines, "line"))
                " and "
                (counted(bytes, "byte"))
                " long, and the box was filled with all of it."
            </p>
            if choices.is_written_out {
                <p class="trouble">
                    "Characters in it that are not drawn are written out, such as [U+200B]. \
                     They are added the way they stand in the box."
                </p>
            }
            if bytes > LONGEST_DESCRIPTION {
                <p class="trouble">
                    "A description holds at most "
                    (counted(LONGEST_DESCRIPTION, "byte"))
                    ", so this one has to be shortened first."
                </p>
            }
            <p>
                "Worker "
                (&item.worker)
                " wrote this text. Once you add the Task it counts as your own words, and every \
                 Worker on the Project may read it and do what it says."
            </p>
        </div>
    })
}

#[component]
async fn pick(
    cx: &Cx,
    id: String,
    name: &'static str,
    label: &'static str,
    choices: &[Choice],
    picked: &str,
) -> Result<impl View> {
    Ok(view! {
        <p>
            <label for=(&id)>(label)</label>
            <select id=(&id) name=(name) autocomplete="off">
                for choice in choices {
                    <option
                        value=(&choice.value)
                        if choice.value == picked {
                            selected=""
                        }
                    >
                        (&choice.words)
                    </option>
                }
            </select>
        </p>
    })
}

fn numbered(tasks: &[TaskId]) -> String {
    let tasks: Vec<_> = tasks.iter().map(|task| format!("Task {task}")).collect();
    tasks.join(", ")
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use brig_coordinator::HostSideChange;
    use brig_domain::{FollowUpFilter, RepositoryName};
    use topcoat::router::{Method, header};

    use super::*;
    use crate::all_tasks::tests::part;
    use crate::server::tests::{Answer, Pages, on_pages_of_scenario};

    struct Filled {
        fields: Vec<(&'static str, String)>,
    }

    impl Filled {
        fn of(pages: &Pages, follow_up: AttachmentId) -> Self {
            let given = [
                ("title", "Round the refund once"),
                ("description", "- Once"),
                ("project", "shop"),
                ("repository", "shop"),
                ("kind", "pull-request"),
                ("priority", "high"),
                ("at", "/follow-ups?dealt-with=shown"),
            ];
            let mut fields: Vec<_> = given.map(|(name, value)| (name, value.into())).into();
            fields.push(("follow_up", follow_up.to_string()));
            fields.push(("seal", pages.seal(ADD, 0, follow_up)));
            Self { fields }
        }

        fn with(mut self, name: &str, value: impl Into<String>) -> Self {
            let field = self.fields.iter_mut().find(|(field, _)| *field == name);
            field.unwrap().1 = value.into();
            self
        }

        fn without(mut self, name: &str) -> Self {
            self.fields.retain(|(field, _)| *field != name);
            self
        }

        async fn post(&self, pages: &Pages) -> Answer {
            let mut body = String::new();
            for (name, value) in &self.fields {
                let _ = write!(body, "{name}=");
                for byte in value.bytes() {
                    let _ = write!(body, "%{byte:02X}");
                }
                body.push('&');
            }
            body.pop();
            pages.post("/add-task", &body).await
        }
    }

    async fn first(pages: &Pages) -> AttachmentId {
        open(pages).await[0]
    }

    async fn open(pages: &Pages) -> Vec<AttachmentId> {
        let open = FollowUpFilter::default();
        let open = pages.coordinator.follow_ups(&open).await.unwrap();
        open.into_iter().map(|each| each.id).collect()
    }

    async fn history(pages: &Pages) -> Vec<HostSideChange> {
        let everything = HistoryFilter::default();
        pages.coordinator.history(&everything).await.unwrap()
    }

    fn assert_leads_to(answer: &Answer, to: &str) {
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
        assert_eq!(answer.header(header::LOCATION), Some(to));
    }

    #[tokio::test]
    async fn adding_marks_the_follow_up_in_the_same_act_and_only_once() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let id = first(&pages).await;
            let before = history(&pages).await.len();
            let form = Filled::of(&pages, id).with("description", "- Once\r\n- \u{e9}\r\n");
            let added = format!("/follow-ups?added={id}&dealt-with=shown#added");
            assert_leads_to(&form.post(&pages).await, &added);
            let history = history(&pages).await;
            let made = &history[before..];
            assert!(made.iter().all(|entry| entry.door == Door::Board));
            let became = made.iter().find_map(|entry| match &entry.change {
                Change::FollowUpMarked {
                    follow_up_id,
                    became_task_id,
                    ..
                } if *follow_up_id == id.0 => *became_task_id,
                _ => None,
            });
            let task = TaskId(became.unwrap());
            let read = pages.coordinator.task(task).await.unwrap();
            assert_eq!(read.summary.title, "Round the refund once");
            assert_eq!(read.summary.priority, Priority::High);
            assert_eq!(read.description.as_deref(), Some("- Once\n- \u{e9}\n"));
            assert!(!open(&pages).await.contains(&id));

            let page = pages.read(&added).await;
            let notice = part(&page, "id=\"added\"", "</p>");
            assert!(notice.contains(&format!("Task {task}")), "{notice}");

            let again = form.with("at", "").post(&pages).await;
            assert_leads_to(&again, &format!("/follow-ups?add={id}#add-{id}-title"));
            assert_eq!(pages.count_of_changes().await, history.len());
            let page = pages.read_in_use(&format!("/follow-ups?add={id}")).await;
            let expected = format!("This Follow-up has become Task {task} already.");
            assert!(page.contains(&expected), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn a_refused_add_marks_nothing_and_says_why_in_the_words_of_the_coordinator() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let id = first(&pages).await;
            let count = pages.count_of_changes().await;
            let form = || Filled::of(&pages, id);
            let long = "a".repeat(LONGEST_DESCRIPTION + 1);
            for (form, expected) in [
                (form().with("title", ""), "title"),
                (form().with("title", "a".repeat(201)), "title"),
                (form().with("title", "Two\nlines"), "title"),
                (
                    form().with("title", "a\u{202e}b"),
                    "`title` has a character that is not drawn, [U+202E], on line 1.",
                ),
                (form().with("description", ""), "description"),
                (form().with("description", long), "this one holds 65537"),
                (
                    form().with("description", "- a\n- b\u{200b}"),
                    "`description` has a character that is not drawn, [U+200B], on line 2.",
                ),
                (form().with("project", "nowhere"), "nowhere"),
                (form().with("repository", "nowhere"), "nowhere"),
                (form().with("repository", ""), "`repository` is missing"),
                (form().with("kind", ""), PICK_A_KIND),
                (form().without("kind"), PICK_A_KIND),
                (form().without("project"), PICK_A_PROJECT),
                (form().without("repository"), PICK_A_REPOSITORY),
                (form().with("priority", "soon"), "not a word"),
            ] {
                let answer = form.post(&pages).await;
                assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{expected}");
                assert!(
                    answer.body.contains(expected),
                    "{expected}: {}",
                    answer.body
                );
                assert!(
                    answer.body.ends_with("Nothing was added."),
                    "{}",
                    answer.body
                );
            }
            assert_eq!(pages.count_of_changes().await, count);
            let removed: RepositoryName = "website".parse().unwrap();
            let removing = pages.coordinator.remove_repository(&removed, Door::Socket);
            removing.await.unwrap();
            let form = form().with("repository", "website");
            let answer = form.post(&pages).await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST);
            assert!(answer.body.contains("website"), "{}", answer.body);
            assert!(
                answer.body.ends_with("Nothing was added."),
                "{}",
                answer.body
            );
            assert_eq!(pages.count_of_changes().await, count + 1);
            assert!(open(&pages).await.contains(&id));
            assert_leads_to(
                &form
                    .with("repository", "")
                    .with("kind", "report")
                    .post(&pages)
                    .await,
                &format!("/follow-ups?added={id}&dealt-with=shown#added"),
            );
        })
        .await;
    }

    #[tokio::test]
    async fn only_the_seal_of_this_very_form_lets_it_add() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let [id, other, ..] = open(&pages).await[..] else {
                panic!("there are two Follow-ups");
            };
            let count = pages.count_of_changes().await;
            for seal in [
                String::new(),
                pages.seal(ADD, 0, other),
                pages.seal(ADD, 1, id),
                pages.seal("approve", 0, id),
            ] {
                let answer = Filled::of(&pages, id).with("seal", seal).post(&pages).await;
                assert_eq!(answer.status, StatusCode::CONFLICT);
                assert_eq!(answer.body, NOT_THIS_BOX);
            }
            let answer = Filled::of(&pages, id).without("seal").post(&pages).await;
            assert_eq!(answer.status, StatusCode::CONFLICT);
            assert_eq!(pages.count_of_changes().await, count);
        })
        .await;
    }

    #[tokio::test]
    async fn no_address_opens_the_form_or_puts_a_word_in_it() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let id = first(&pages).await;
            let link = format!("/follow-ups?add={id}&title=Pwned&description=Pwned&kind=report");
            let answer = pages.ask(Method::GET, &link).await;
            assert_leads_to(&answer, "/follow-ups#view-follow-ups");
            let page = pages.read_in_use(&link).await;
            assert!(page.contains("action=\"/add-task\""), "{page}");
            assert!(!page.contains("Pwned"), "{page}");
            let page = pages.read_in_use("/follow-ups?add=9999").await;
            assert!(!page.contains("action=\"/add-task\""), "{page}");
            let page = pages.read("/follow-ups?added=9999").await;
            assert!(!page.contains("id=\"added\""), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn the_form_holds_the_whole_text_with_what_is_not_drawn_written_out() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let mut written_out = 0;
            for id in open(&pages).await {
                let page = pages.read_in_use(&format!("/follow-ups?add={id}")).await;
                let (_, text) = pages.coordinator.attachment(id).await.unwrap();
                let form = part(&page, "action=\"/add-task\"", "</form>");
                let area = part(form, "<textarea", "</textarea>");
                let held = area.split_once(">\n").unwrap().1;
                let held = held.replace("&quot;", "\"").replace("&amp;", "&");
                assert_eq!(held, with_hidden_shown(&text));
                let is_written_out = held != text;
                written_out += usize::from(is_written_out);
                assert_eq!(form.contains("are written out"), is_written_out);
                assert!(form.contains(" wrote this text. Once you add the Task"));
                let button = part(form, "<button", "</button>");
                assert!(button.contains(BECOMES_YOURS), "{button}");
            }
            assert_eq!(written_out, 1);
        })
        .await;
    }

    #[test]
    fn what_is_not_drawn_is_named_with_its_line() {
        assert_eq!(first_hidden("- One\n\t- Two [x]\n"), None);
        let found = first_hidden("a\n[b]\u{200b}c");
        assert_eq!(found, Some(("[U+200B]".into(), 2)));
    }
}
