use std::collections::{BTreeMap, BTreeSet};

use brig_coordinator::{Claim, TaskSummary, Update};
use brig_domain::{Cause, Examination, Outcome, Stage, TaskFilter, TaskId};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::router::error::{SeeOther, see_other};
use topcoat::router::request::uri;
use topcoat::router::{page, route};
use topcoat::runtime::{PrefetchMode, connected, link_attrs};
use topcoat::view::{View, component, emit, live, view};

use crate::address::{
    Address, Filter, IN_PROGRESS, View as BoardView, card_id, counts_id, project_id, row_id,
    ticket_id,
};
use crate::all_tasks::no_tasks_yet;
use crate::decisions::only_on_what_there_is;
use crate::links::ticket;
use crate::page::frame;
use crate::results::{examined, outcome_in_words};
use crate::session::{SignedInUpdates, coordinator};
use crate::standing::{is_held_up_by, numbered, stage_in_words};
use crate::workers::workers;

const MOST_HELD_UP_NAMED: usize = 5;

#[route(GET "/")]
async fn first_view(cx: &Cx) -> Result<SeeOther> {
    Ok(see_other(IN_PROGRESS))
}

#[page("/in-progress")]
async fn in_progress(cx: &Cx) -> Result<impl View> {
    let query = uri(cx).query().unwrap_or_default();
    let address = Address::from_query(BoardView::InProgress, query);
    only_on_what_there_is(cx, &address).await?;
    let (shown, held) = (address.clone(), address.clone());
    Ok(view! {
        frame(
            address: address,
            kanbans(address: shown)
            workers(address: held)
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Plan,
    Implement,
    ChecksAndSelfReview,
    WaitingForYou,
    Opening,
}

impl Column {
    const EVERY: [Self; 5] = [
        Self::Plan,
        Self::Implement,
        Self::ChecksAndSelfReview,
        Self::WaitingForYou,
        Self::Opening,
    ];

    fn of(task: &TaskSummary, claim: &Claim) -> Self {
        if task.waits_for_operator() {
            return Self::WaitingForYou;
        }
        match claim.progress.stage {
            Some(Stage::Plan) => Self::Plan,
            Some(Stage::Implement | Stage::Investigate) => Self::Implement,
            Some(Stage::Checks | Stage::SelfReview | Stage::Verdict) => Self::ChecksAndSelfReview,
            None => Self::WaitingForYou,
            Some(Stage::Open) => Self::Opening,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Plan => "Plan",
            Self::Implement => "Implement",
            Self::ChecksAndSelfReview => "Checks and Self-review",
            Self::WaitingForYou => "Waiting for you",
            Self::Opening => "Opening",
        }
    }

    const fn word(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Implement => "implement",
            Self::ChecksAndSelfReview => "checks",
            Self::WaitingForYou => "waiting",
            Self::Opening => "opening",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Project {
    name: String,
    oldest: TaskId,
    counts: String,
    cards: Vec<Card>,
}

#[derive(Debug, PartialEq, Eq)]
struct Card {
    id: TaskId,
    column: Column,
    title: String,
    place: Option<Place>,
    waits: Option<String>,
    is_stuck: bool,
    stuck_at: Option<&'static str>,
    is_silent: bool,
    marks: BTreeMap<Examination, Outcome>,
    holds_up: Option<String>,
    worker: String,
    ticket: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Place {
    Words(&'static str),
    Change { key: String, round: Option<u32> },
}

impl Card {
    fn of(task: &TaskSummary, claim: &Claim, all: &[TaskSummary]) -> Self {
        let held_up = all.iter().filter(|other| is_held_up_by(other, task.id));
        let held_up: Vec<_> = held_up.map(|other| other.id).collect();
        let stage = claim.progress.stage;
        Self {
            id: task.id,
            column: Column::of(task, claim),
            title: task.title.clone(),
            place: Place::of(claim),
            waits: stage.is_none().then(|| why_it_waits(&claim.causes)),
            is_stuck: claim.is_stuck,
            stuck_at: stage.filter(|_| claim.is_stuck).map(stage_in_words),
            is_silent: claim.is_worker_silent,
            marks: claim.marks.clone(),
            holds_up: (!held_up.is_empty()).then(|| a_few(&held_up)),
            worker: claim.worker.clone(),
            ticket: task.ticket.clone(),
        }
    }
}

impl Place {
    fn of(claim: &Claim) -> Option<Self> {
        let progress = &claim.progress;
        if progress.is_sent_back {
            return Some(Self::Words("Sent back"));
        }
        if claim.approved.is_some() {
            return Some(Self::Words("Approved, not yet opened"));
        }
        if let Some(key) = &progress.change {
            return Some(Self::Change {
                key: key.to_string(),
                round: progress.round,
            });
        }
        let stage = progress.stage?;
        let is_said = matches!(stage, Stage::Verdict | Stage::Investigate);
        is_said.then(|| Self::Words(stage_in_words(stage)))
    }
}

fn why_it_waits(causes: &BTreeSet<Cause>) -> String {
    let found = [
        (Cause::SentBack, "you sent it back before"),
        (Cause::ApprovalDropped, "your approval was dropped"),
        (Cause::WatchedPath, "a Watched Path matched"),
        (Cause::BaseNotChecked, "a base could not be checked"),
        (Cause::NotThrough, "a Change is not through"),
    ];
    let found = found.into_iter();
    let found = found.filter_map(|(cause, words)| causes.contains(&cause).then_some(words));
    let is_said = |cause: &Cause| !cause.is_found_by_coordinator();
    let said = causes.iter().any(is_said);
    let reasons: Vec<_> = found
        .chain(said.then_some("its Worker named a cause"))
        .collect();
    if reasons.is_empty() {
        "Review first".into()
    } else {
        format!("Review first: {}", reasons.join(", "))
    }
}

fn a_few(tasks: &[TaskId]) -> String {
    match tasks.split_at_checked(MOST_HELD_UP_NAMED) {
        Some((named, more)) if !more.is_empty() => {
            format!("{} and {} more", numbered(named), more.len())
        }
        _ => numbered(tasks),
    }
}

const fn is_told_by_its_sign(outcome: Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Passed | Outcome::Missing | Outcome::NotPassed
    )
}

fn by_project(tasks: &[TaskSummary]) -> Vec<Project> {
    let mut projects: BTreeMap<&str, Vec<&TaskSummary>> = BTreeMap::new();
    for task in tasks {
        projects.entry(&task.project).or_default().push(task);
    }
    let projects = projects.into_iter().filter_map(|(name, of_it)| {
        let count = |filter: Filter| of_it.iter().filter(|task| filter.admits(task)).count();
        let cards = of_it.iter().filter_map(|task| {
            let claim = task.claim.as_ref()?;
            Some(Card::of(task, claim, tasks))
        });
        Some(Project {
            name: name.to_owned(),
            oldest: of_it.first()?.id,
            counts: format!(
                "{} ready, {} blocked, {} complete",
                count(Filter::Ready),
                count(Filter::Blocked),
                count(Filter::Complete)
            ),
            cards: cards.collect(),
        })
    });
    projects.collect()
}

async fn read(cx: &Cx, updates: &SignedInUpdates<'_>) -> Result<Vec<Project>> {
    let everything = TaskFilter::default();
    let tasks = updates.read(|| coordinator(cx).tasks(&everything));
    Ok(by_project(&tasks.await?))
}

const fn changes_a_card(update: Update) -> bool {
    matches!(update, Update::Task(_) | Update::Project | Update::Silence)
}

#[component]
async fn kanbans(cx: &Cx, address: Address) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        let mut projects = read(cx, &updates).await?;
        loop {
            let token = emit! {
                <h1 class="unseen">"In progress"</h1>
                if projects.is_empty() {
                    no_tasks_yet()
                }
                if projects.iter().any(|project| !project.cards.is_empty()) {
                    <div class="columns heads" aria-hidden="true">
                        for column in Column::EVERY {
                            <p>(column.name())</p>
                        }
                    </div>
                }
                for project in &projects {
                    <section class="project" id=(project_id(project.oldest))>
                        <h2 tabindex="-1">
                            (&project.name)
                            " "
                            <a
                                class="dim"
                                id=(counts_id(project.oldest))
                                (link_attrs(
                                    cx,
                                    address.listing(Filter::All, &project_id(project.oldest)),
                                    PrefetchMode::Never,
                                ))
                            >
                                (&project.counts)
                            </a>
                        </h2>
                        if project.cards.is_empty() {
                            <p class="dim">"Nothing in progress."</p>
                        } else {
                            kanban(project: project, address: &address)
                        }
                    </section>
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(changes_a_card).await?;
                let now = read(cx, &updates).await?;
                if now != projects {
                    projects = now;
                    break;
                }
            }
        }
    })
}

#[component]
async fn kanban(cx: &Cx, project: &Project, address: &Address) -> Result<impl View> {
    let is_empty = |column| !project.cards.iter().any(|card| card.column == column);
    Ok(view! {
        <div class="columns">
            for column in Column::EVERY {
                <section
                    class="column"
                    id=(format!("{}-{}", project_id(project.oldest), column.word()))
                    data-column=(column.word())
                    if is_empty(column) {
                        data-empty=""
                    }
                >
                    <h3>(column.name())</h3>
                    if !is_empty(column) {
                        <ul>
                            for shown in project.cards.iter().filter(|card| card.column == column) {
                                card(card: shown, address: address)
                            }
                        </ul>
                    }
                </section>
            }
        </div>
    })
}

#[component]
async fn card(cx: &Cx, card: &Card, address: &Address) -> Result<impl View> {
    let is_picked = address.picked == Some(card.id);
    Ok(view! {
        <li id=(card_id(card.id))>
            <a
                class="card"
                id=(row_id(card.id))
                (link_attrs(cx, address.picking(card.id), PrefetchMode::Never))
                if is_picked {
                    aria-current="true"
                }
            >
                <span class="title">(&card.title)</span>
                match &card.place {
                    Some(Place::Words(words)) => <span class="place">(*words)</span>,
                    Some(Place::Change { key, round }) => {
                        <span class="place">
                            "Change "
                            <code>(key)</code>
                            if let Some(round) = round {
                                ", round "
                                (round.to_string())
                            }
                        </span>
                    },
                    None => {},
                }
                if let Some(waits) = &card.waits {
                    <span class="waits">(waits)</span>
                }
                if card.is_stuck {
                    <span class="waits">"Stuck, has a question"</span>
                }
                if let Some(stage) = card.stuck_at {
                    <span class="dim">"Stage: " (stage)</span>
                }
                if card.is_silent {
                    <span class="waits">"Worker silent"</span>
                }
                if !card.marks.is_empty() {
                    <span class="marks">
                        for (&examination, &outcome) in &card.marks {
                            <span data-outcome=(outcome_in_words(outcome))>
                                (examined(examination))
                                <span class=(if is_told_by_its_sign(outcome) { "unseen" } else { "said" })>
                                    " "
                                    (outcome_in_words(outcome))
                                </span>
                            </span>
                            " "
                        }
                    </span>
                }
                if let Some(held_up) = &card.holds_up {
                    <span class="dim">"Holds up " (held_up)</span>
                }
                <span class="dim">
                    "#"
                    (card.id.to_string())
                    " \u{b7} "
                    (&card.worker)
                </span>
            </a>
            if let Some(identifier) = &card.ticket {
                <p class="leads dim">
                    "Ticket "
                    ticket(identifier: identifier, id: ticket_id(card.id))
                </p>
            }
        </li>
    })
}

#[cfg(test)]
mod tests {
    use brig_coordinator::Door;
    use brig_domain::{CoveredCommits, NewWorker, Progress, TaskState};

    use super::*;
    use crate::all_tasks::tests::{ESCAPED, MARKUP, part};
    use crate::server::tests::{Pages, on_pages};
    use crate::standing::tests::{claim, task};

    fn card(claim: &Claim) -> Card {
        let held = task(TaskState::Claimed, Some(claim.clone()));
        Card::of(&held, claim, &[])
    }

    fn at(stage: Option<Stage>, change: Option<&str>, round: Option<u32>) -> Claim {
        let held = claim(stage, round);
        Claim {
            progress: Progress {
                change: change.map(|key| key.to_owned().try_into().unwrap()),
                ..held.progress
            },
            ..held
        }
    }

    impl Pages {
        pub async fn worker(&self, name: &str) -> i64 {
            let worker = NewWorker {
                name: Some(name.parse().unwrap()),
                repository: None,
                brig_worker_version: "0.1.0".into(),
                kit_hash: "0".repeat(64),
                kits: vec!["org/own:1".into()],
            };
            let registered = self.coordinator.register_worker(worker, Door::Socket);
            registered.await.unwrap().worker
        }

        pub async fn confirm(&self, name: &str) {
            let name = name.parse().unwrap();
            let confirmed = self.coordinator.confirm_worker(&name, Door::Socket);
            confirmed.await.unwrap();
        }
    }

    fn words(markup: &str) -> String {
        let pieces = markup.split('<').enumerate().map(|(index, piece)| {
            let text = piece.split_once('>').map(|(_, text)| text);
            if index == 0 { piece } else { text.unwrap() }
        });
        let words: String = pieces.collect();
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn counts(page: &str) -> String {
        words(part(page, "<p id=\"counts\">", "</p>"))
    }

    #[test]
    fn a_card_is_under_the_stage_its_task_shows() {
        let change = |round| {
            Some(Place::Change {
                key: "api".into(),
                round,
            })
        };
        for (stage, key, round, column, place) in [
            (Some(Stage::Plan), None, None, Column::Plan, None),
            (
                Some(Stage::Investigate),
                None,
                None,
                Column::Implement,
                Some(Place::Words("Investigate")),
            ),
            (
                Some(Stage::Implement),
                Some("api"),
                None,
                Column::Implement,
                change(None),
            ),
            (
                Some(Stage::Checks),
                Some("api"),
                Some(2),
                Column::ChecksAndSelfReview,
                change(Some(2)),
            ),
            (
                Some(Stage::SelfReview),
                Some("api"),
                Some(1),
                Column::ChecksAndSelfReview,
                change(Some(1)),
            ),
            (
                Some(Stage::Verdict),
                None,
                None,
                Column::ChecksAndSelfReview,
                Some(Place::Words("Verdict")),
            ),
            (None, None, None, Column::WaitingForYou, None),
            (Some(Stage::Open), None, None, Column::Opening, None),
        ] {
            let shown = card(&at(stage, key, round));
            assert_eq!((shown.column, shown.place), (column, place), "{stage:?}");
            assert_eq!(shown.waits.is_some(), column == Column::WaitingForYou);
        }
        let mut sent_back = at(Some(Stage::Implement), None, None);
        sent_back.progress.is_sent_back = true;
        let shown = card(&sent_back);
        assert_eq!(shown.column, Column::Implement);
        assert_eq!(shown.place, Some(Place::Words("Sent back")));
        let mut approved = at(Some(Stage::Open), None, None);
        approved.approved = CoveredCommits::of([])
            .ok()
            .map(|commits| brig_coordinator::Approved {
                commits,
                unread: Vec::new(),
            });
        let shown = card(&approved);
        assert_eq!(shown.column, Column::Opening);
        assert_eq!(shown.place, Some(Place::Words("Approved, not yet opened")));
    }

    #[test]
    fn a_stuck_card_waits_for_you_and_says_where_its_task_stood() {
        let stuck = |stage| Claim {
            is_stuck: true,
            ..at(stage, None, None)
        };
        let shown = card(&stuck(Some(Stage::Plan)));
        assert_eq!(shown.column, Column::WaitingForYou);
        assert_eq!((shown.is_stuck, shown.stuck_at), (true, Some("Plan")));
        assert_eq!((shown.waits, shown.is_silent), (None, false));
        let shown = card(&Claim {
            is_worker_silent: true,
            ..stuck(Some(Stage::Open))
        });
        assert_eq!(shown.column, Column::WaitingForYou);
        assert!(shown.is_silent);
        let shown = card(&stuck(None));
        assert_eq!((shown.is_stuck, shown.stuck_at), (true, None));
        assert_eq!(shown.waits.as_deref(), Some("Review first"));
        let silent = Claim {
            is_worker_silent: true,
            ..at(Some(Stage::Plan), None, None)
        };
        let shown = card(&silent);
        assert_eq!(shown.column, Column::Plan);
        assert!(shown.is_silent && !shown.is_stuck);
    }

    #[test]
    fn why_a_task_waits_is_what_the_coordinator_found_and_not_what_its_worker_said() {
        for (causes, expected) in [
            (&[][..], "Review first"),
            (
                &[Cause::NotThrough],
                "Review first: a Change is not through",
            ),
            (
                &[Cause::WatchedPath, Cause::ApprovalDropped],
                "Review first: your approval was dropped, a Watched Path matched",
            ),
            (
                &[Cause::NotThrough, Cause::BaseNotChecked],
                "Review first: a base could not be checked, a Change is not through",
            ),
            (
                &[Cause::WatchedPath, Cause::SentBack],
                "Review first: you sent it back before, a Watched Path matched",
            ),
            (
                &[
                    Cause::HighRisk,
                    Cause::SensitiveArea,
                    Cause::JudgementCall,
                    Cause::CriterionNotMet,
                    Cause::FindingOpen,
                    Cause::RoundsExhausted,
                ],
                "Review first: its Worker named a cause",
            ),
            (
                &[Cause::NotThrough, Cause::HighRisk],
                "Review first: a Change is not through, its Worker named a cause",
            ),
        ] {
            assert_eq!(why_it_waits(&causes.iter().copied().collect()), expected);
        }
    }

    #[test]
    fn a_card_names_a_few_of_the_tasks_it_holds_up() {
        let held = claim(Some(Stage::Plan), None);
        let picked = TaskSummary {
            depends_on: Vec::new(),
            ..task(TaskState::Claimed, Some(held.clone()))
        };
        let depends = |id, state| TaskSummary {
            id: TaskId(id),
            depends_on: vec![picked.id],
            ..task(state, None)
        };
        let mut all = vec![
            picked.clone(),
            depends(10, TaskState::Cancelled),
            depends(11, TaskState::Blocked),
        ];
        let holds_up = |all: &[_]| Card::of(&picked, &held, all).holds_up;
        assert_eq!(holds_up(&all), Some("#11".into()));
        all.extend((12..=15).map(|id| depends(id, TaskState::Blocked)));
        let five = "#11, #12, #13, #14, #15";
        assert_eq!(holds_up(&all), Some(five.into()));
        all.extend((16..=17).map(|id| depends(id, TaskState::Blocked)));
        assert_eq!(holds_up(&all), Some(format!("{five} and 2 more")));
        assert_eq!(holds_up(&all[..2]), None);
    }

    #[tokio::test]
    async fn a_project_with_nothing_in_progress_has_no_kanban_and_still_counts() {
        on_pages(async |pages| {
            let page = pages.read("/in-progress").await;
            assert!(page.contains("There are no Tasks yet."), "{page}");
            pages.create("web").await;
            pages.create("api").await;
            let ended = pages.add("web", "Ended", &[]).await;
            let waits = pages.add("web", "Waits", &[ended]).await;
            let api = pages.add("api", &format!("Held {MARKUP}"), &[]).await;
            pages.add("api", "Ready", &[]).await;
            let page = pages.read("/in-progress").await;
            assert!(!page.contains("class=\"column"), "{page}");
            assert!(page.find("<h2 tabindex=\"-1\">api") < page.find("<h2 tabindex=\"-1\">web"));

            let ada = pages.worker("ada").await;
            pages.confirm("ada").await;
            pages.coordinator.next_task(ada).await.unwrap().unwrap();
            let page = pages.read(&format!("/in-progress?task={waits}")).await;
            let web = part(&page, "<h2 tabindex=\"-1\">web", "</section>");
            assert!(web.contains("0 ready, 1 blocked, 0 complete"), "{web}");
            assert!(!web.contains("Nothing in progress."), "{web}");
            let api_section = part(&page, "<h2 tabindex=\"-1\">api", "</h2>");
            assert!(api_section.contains("2 ready, 0 blocked"), "{page}");
            let link = format!("/tasks?task={waits}#project-{api}");
            assert!(api_section.contains(&link), "{api_section}");
            assert!(page.contains("Nothing in progress."), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn a_card_says_what_the_host_side_wrote_and_none_of_it_is_markup() {
        on_pages(async |pages| {
            pages.create("web").await;
            let held = pages.add("web", &format!("Held {MARKUP}"), &[]).await;
            let waits = pages.add("web", "Waits", &[held]).await;
            let ada = pages.worker("ada").await;
            pages.confirm("ada").await;
            pages.coordinator.next_task(ada).await.unwrap().unwrap();
            let page = pages.read(&format!("/in-progress?task={held}")).await;
            assert!(!page.contains(MARKUP), "{page}");
            let shown = part(&page, "<li id=\"card-", "</li>");
            assert!(shown.contains(ESCAPED), "{shown}");
            assert!(shown.contains("aria-current=\"true\""), "{shown}");
            assert!(shown.contains(&format!("Holds up #{waits}")), "{shown}");
            assert!(shown.contains("\u{b7} ada"), "{shown}");
            let page = pages.read("/in-progress?filter=ready&unfolded=1").await;
            assert!(page.contains("class=\"card\""), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn every_view_says_which_workers_are_free() {
        on_pages(async |pages| {
            let nobody = "Nothing is waiting for you No Worker is free";
            let ada = pages.worker("ada").await;
            for view in BoardView::EVERY {
                assert_eq!(counts(&pages.read(view.path()).await), nobody);
            }
            pages.confirm("ada").await;
            pages.worker("grace").await;
            pages.confirm("grace").await;
            for view in BoardView::EVERY {
                let expected = "Nothing is waiting for you Free: ada, grace";
                assert_eq!(counts(&pages.read(view.path()).await), expected);
            }
            pages.create("web").await;
            pages.add("web", "Held", &[]).await;
            pages.coordinator.next_task(ada).await.unwrap().unwrap();
            for view in BoardView::EVERY {
                let expected = "Nothing is waiting for you Free: grace";
                assert_eq!(counts(&pages.read(view.path()).await), expected);
            }
        })
        .await;
    }
}
