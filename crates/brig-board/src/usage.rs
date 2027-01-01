use std::sync::Arc;
use std::time::Duration;

use brig_coordinator::{ReadError, TaskUsageUpdates};
use brig_domain::{
    TaskId, claim_in_words, in_dollars, missed_usage_in_words, model_in_words, no_usage_in_words,
    rest_in_words, usage_notes, usage_place_in_words,
};
use brig_proto::host::{GetTaskUsageResponse, UsageLine, UsageOfClaim, UsageSpent};
use jiff::Timestamp;
use tokio::time::{sleep, timeout};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::connected;
use topcoat::view::{View, component, emit, live, view};

use crate::panel::in_local_time;
use crate::session::{BEFORE_ASKING_AGAIN, SignedInUpdates, coordinator, logged};

const MOST_THE_PAGE_WAITS: Duration = Duration::from_millis(250);
const NUMBERS: [&str; 6] = [
    "Requests",
    "Input",
    "Output",
    "Cache read",
    "Cache write",
    "Estimate",
];

#[derive(PartialEq)]
enum Shown {
    NotReadYet,
    NoTask,
    Usage(Arc<GetTaskUsageResponse>),
}

impl From<Option<Arc<GetTaskUsageResponse>>> for Shown {
    fn from(read: Option<Arc<GetTaskUsageResponse>>) -> Self {
        read.map_or(Self::NoTask, Self::Usage)
    }
}

async fn first(updates: &mut TaskUsageUpdates) -> Result<Shown, ReadError> {
    match timeout(MOST_THE_PAGE_WAITS, updates.now()).await {
        Ok(read) => Ok(read?.into()),
        Err(_) => Ok(not_in_time(updates)),
    }
}

fn not_in_time(updates: &TaskUsageUpdates) -> Shown {
    updates.last_read().map_or(Shown::NotReadYet, Shown::Usage)
}

async fn next(updates: &mut TaskUsageUpdates, signed_in: &SignedInUpdates<'_>) -> Result<Shown> {
    loop {
        let read = logged(updates.next().await);
        signed_in.leave_when_signed_out().await?;
        match read {
            Ok(read) => return Ok(read.into()),
            Err(_) => sleep(BEFORE_ASKING_AGAIN).await,
        }
    }
}

enum Name<'a> {
    Line(&'static str, Option<&'a str>),
    Review(&'a str),
    Rest(String),
}

struct Row<'a> {
    id: String,
    name: Name<'a>,
    spent: UsageSpent,
}

fn rows_of(line: &UsageLine, claim: usize) -> Vec<Row<'_>> {
    let place = usage_place_in_words(line.place());
    let change = line.change.as_deref();
    let id = format!(
        "usage-{claim}.{}.{}",
        line.place,
        change.unwrap_or_default()
    );
    let row = |within: &str, name, spent: &Option<UsageSpent>| Row {
        id: format!("{id}{within}"),
        name,
        spent: spent.clone().unwrap_or_default(),
    };
    let mut rows = vec![row("", Name::Line(place, change), &line.spent)];
    rows.extend(line.reviews.iter().map(|review| {
        let name = &review.skill_name;
        row(&format!(".of.{name}"), Name::Review(name), &review.spent)
    }));
    if line.rest.is_some() {
        let name = Name::Rest(rest_in_words(line.more_reviews));
        rows.push(row(".rest", name, &line.rest));
    }
    rows
}

fn grouped(number: &str) -> String {
    let (whole, decimals) = number.split_at(number.find('.').unwrap_or(number.len()));
    let mut shown = String::with_capacity(number.len() * 4 / 3 + 1);
    for (at, digit) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at).is_multiple_of(3) {
            shown.push(',');
        }
        shown.push(digit);
    }
    shown + decimals
}

fn numbers_of(spent: &UsageSpent) -> [String; NUMBERS.len()] {
    [
        spent.requests.to_string(),
        spent.input_tokens.to_string(),
        spent.output_tokens.to_string(),
        spent.cache_read_tokens.to_string(),
        spent.cache_write_tokens.to_string(),
        in_dollars(spent.estimate_usd_micros),
    ]
    .map(|number| grouped(&number))
}

fn local_time(at_ms: i64) -> Result<String, jiff::Error> {
    Timestamp::from_millisecond(at_ms).map(in_local_time)
}

#[component]
pub async fn usage(cx: &Cx, task: TaskId) -> Result<impl View> {
    Ok(live! {
        let signed_in = SignedInUpdates::follow(cx).await?;
        let mut updates = coordinator(cx).follow_task_usage(task);
        let mut shown = match logged(first(&mut updates).await) {
            Err(_) if connected(cx) => Shown::NotReadYet,
            read => read?,
        };
        loop {
            let token = emit! {
                match &shown {
                    Shown::NoTask => {},
                    Shown::NotReadYet => {
                        heading()
                        <p class="hint">"Adding up what this Task used\u{2026}"</p>
                    },
                    Shown::Usage(usage) => {
                        heading()
                        usage_of_the_task(usage: usage)
                    },
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                let now = next(&mut updates, &signed_in).await?;
                if now != shown {
                    shown = now;
                    break;
                }
            }
        }
    })
}

#[component]
async fn heading(cx: &Cx) -> Result<impl View> {
    Ok(view! { <h3 id="usage">"Usage"</h3> })
}

#[component]
async fn usage_of_the_task(cx: &Cx, usage: &GetTaskUsageResponse) -> Result<impl View> {
    let nothing = no_usage_in_words(usage);
    let missed = missed_usage_in_words(usage, local_time)?;
    Ok(view! {
        if let Some(nothing) = nothing {
            <p>(nothing) "."</p>
        } else {
            for note in usage_notes(usage) {
                <p class="dim">(note) "."</p>
            }
        }
        if !missed.is_empty() {
            <div class="notice" id="missed-usage">
                for line in &missed {
                    <p>(line) "."</p>
                }
            </div>
        }
        if nothing.is_none() {
            table(usage: usage)
        }
    })
}

#[component]
async fn table(cx: &Cx, usage: &GetTaskUsageResponse) -> Result<impl View> {
    let total = usage.total.clone().unwrap_or_default();
    Ok(view! {
        <div class="wide used" id="usage-table" role="region" tabindex="0" aria-labelledby="usage">
            <table class="usage" aria-labelledby="usage">
                <thead>
                    <tr>
                        <th scope="col">"Stage"</th>
                        for number in NUMBERS {
                            <th scope="col">(number)</th>
                        }
                    </tr>
                </thead>
                for (number, claim) in usage.claims.iter().enumerate() {
                    of_claim(usage: usage, claim: claim, number: number)
                }
                <tfoot id="usage-total">
                    <tr>
                        <th scope="row">"Total"</th>
                        cells(spent: &total)
                    </tr>
                    models(id: "usage-total.models".into(), spent: &total)
                </tfoot>
            </table>
        </div>
    })
}

#[component]
async fn of_claim(
    cx: &Cx,
    usage: &GetTaskUsageResponse,
    claim: &UsageOfClaim,
    number: usize,
) -> Result<impl View> {
    let heading = claim_in_words(usage, claim, local_time)?;
    let rows = claim.lines.iter().flat_map(|line| rows_of(line, number));
    let rows: Vec<_> = rows.collect();
    Ok(view! {
        <tbody id=(format!("usage-{number}"))>
            <tr id=(format!("usage-{number}.claim"))>
                <th class="claim" scope="rowgroup" colspan=((NUMBERS.len() + 1).to_string())>
                    <p>(heading)</p>
                </th>
            </tr>
            for row in &rows {
                <tr
                    id=(&row.id)
                    if !matches!(row.name, Name::Line(..)) {
                        class="within"
                    }
                >
                    <th scope="row">
                        match &row.name {
                            Name::Line(place, change) => {
                                (*place)
                                if let Some(change) = change {
                                    " "
                                    <code>(*change)</code>
                                }
                            },
                            Name::Review(skill) => {
                                "review "
                                <code>(*skill)</code>
                            },
                            Name::Rest(words) => (words),
                        }
                    </th>
                    cells(spent: &row.spent)
                </tr>
                models(id: format!("models-of-{}", row.id), spent: &row.spent)
            }
        </tbody>
    })
}

#[component]
async fn cells(cx: &Cx, spent: &UsageSpent) -> Result<impl View> {
    Ok(view! {
        for number in numbers_of(spent) {
            <td>(number)</td>
        }
    })
}

#[component]
async fn models(cx: &Cx, id: String, spent: &UsageSpent) -> Result<impl View> {
    let more = match (spent.models.is_empty(), spent.more_models) {
        (_, 0) => String::new(),
        (true, more) => format!("{more} not named"),
        (false, more) => format!(" and {more} more"),
    };
    Ok(view! {
        if spent.requests > 0 {
            <tr class="models" id=(id)>
                <td colspan=((NUMBERS.len() + 1).to_string())>
                    <p>
                        <span class="unseen">"Models: "</span>
                        for (at, model) in spent.models.iter().enumerate() {
                            if at > 0 {
                                ", "
                            }
                            <code>(model_in_words(model))</code>
                        }
                        (more)
                    </p>
                </td>
            </tr>
        }
    })
}

#[cfg(test)]
mod tests {
    use brig_testkit::{add_usage, request};

    use super::*;
    use crate::all_tasks::tests::part;
    use crate::server::tests::{on_pages, on_pages_of_scenario};

    const FIGURES: [&str; 6] = ["Usage", "usage", "tokens", "claude-", "0.1200", "Estimate"];

    fn of_the_panel(page: &str) -> &str {
        part(page, "<h3 id=\"usage\">", "</aside>")
    }

    #[test]
    fn a_number_is_grouped_by_thousands_and_keeps_its_decimals() {
        for (number, expected) in [
            ("0", "0"),
            ("999", "999"),
            ("1000", "1,000"),
            ("123456", "123,456"),
            ("18446744073709551615", "18,446,744,073,709,551,615"),
            ("0.000001", "0.000001"),
            ("1234.500000", "1,234.500000"),
        ] {
            assert_eq!(grouped(number), expected);
        }
    }

    #[tokio::test]
    async fn no_figure_stands_anywhere_but_in_the_panel_of_its_task() {
        on_pages_of_scenario("usage-by-stage", async |pages| {
            for view in ["/in-progress", "/tasks", "/follow-ups", "/refusals"] {
                let page = pages.read_in_use(view).await;
                for figure in FIGURES {
                    assert!(!page.contains(figure), "{figure} in {view}");
                }
                for task in 1..=4 {
                    let page = pages.read(&format!("{view}?task={task}")).await;
                    let (around, panel) = page.split_once("<aside").unwrap();
                    for figure in FIGURES {
                        assert!(!around.contains(figure), "{figure} in {view} of {task}");
                    }
                    assert!(of_the_panel(panel).contains("claude-sonnet-5-6 medium"));
                }
            }
            let document = pages.read("/tasks?task=1&attachment=1").await;
            assert!(document.contains("class=\"document\""));
            for figure in FIGURES {
                assert!(!document.contains(figure), "{figure}");
            }
        })
        .await;
    }

    #[tokio::test]
    async fn a_task_without_usage_says_why_and_one_that_is_not_there_says_nothing() {
        on_pages_of_scenario("all-tasks", async |pages| {
            let ended = pages.read("/tasks?task=1").await;
            let words = "<p>No Usage has come in for this Task.</p>";
            assert!(of_the_panel(&ended).contains(words), "{ended}");
            let ready = pages.read("/tasks?task=2").await;
            let words = "<p>No Worker has held this Task, so it has no Usage.</p>";
            assert!(of_the_panel(&ready).contains(words), "{ready}");
        })
        .await;
        on_pages_of_scenario("held-task", async |pages| {
            let held = pages.read("/tasks?task=1").await;
            let words = "<p>No Usage has come in for this Task yet.</p>";
            assert!(of_the_panel(&held).contains(words), "{held}");
            assert!(!of_the_panel(&held).contains("<table"));
        })
        .await;
        on_pages(async |pages| {
            let page = pages.read("/tasks?task=99").await;
            assert!(page.contains("There is no Task 99."));
            assert!(!page.contains("id=\"usage\""));
        })
        .await;
    }

    #[tokio::test]
    async fn a_page_that_would_wait_too_long_gives_what_was_read_last_or_says_so() {
        on_pages_of_scenario("held-task", async |pages| {
            let mut updates = pages.coordinator.follow_task_usage(TaskId(1));
            assert!(not_in_time(&updates) == Shown::NotReadYet);
            let Shown::Usage(read) = Shown::from(updates.next().await.unwrap()) else {
                panic!("there is such a Task");
            };
            let now = Timestamp::now();
            let rows = vec![request("a", now + Duration::from_secs(60))];
            add_usage(&pages.coordinator, 1, rows).await.unwrap();
            let mut opened_later = pages.coordinator.follow_task_usage(TaskId(1));
            assert!(not_in_time(&opened_later) == Shown::Usage(read));
            let now = opened_later.now().await.unwrap().unwrap();
            assert_eq!(now.total.as_ref().unwrap().requests, 1);
        })
        .await;
    }
}
