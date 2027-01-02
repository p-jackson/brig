use std::net::{Ipv4Addr, TcpListener};
use std::time::Duration;

use anyhow::{Context, Result};
use brig_testkit::{BrigHome, CallingWorker, LiveWorker, SbxStandIn, build_scenario};
use serde_json::{Value, json};
use snapbox::str;
use tokio::runtime::Runtime;

use crate::new_home;
use crate::worker::saying;

const QUIET: Duration = Duration::from_mins(16);
const SCENARIOS: [&str; 8] = [
    "all-tasks",
    "attachments",
    "follow-ups",
    "in-progress",
    "in-progress-with-free-workers",
    "refusals",
    "verdicts",
    "held-task",
];

pub fn read(home: &BrigHome, arguments: &[&str]) -> Result<Value> {
    let listing = SbxStandIn::new()?;
    if arguments.starts_with(&["worker"]) {
        listing.expect(["ls", "--json"], &saying("[]"))?;
    }
    let listed = home
        .brig(arguments)
        .envs(listing.environment())
        .assert()
        .code(0);
    Ok(serde_json::from_slice(&listed.get_output().stdout)?)
}

fn the_same_as_the_lists_say(home: &BrigHome) -> Result<Value> {
    let tasks = read(home, &["task", "list", "--all", "--json"])?;
    let workers = read(home, &["worker", "list", "--json"])?;
    let refusals = read(home, &["refusal", "list", "--json"])?;
    let rows = |list: &Value, name: &str| {
        let rows = list[name].as_array().cloned();
        rows.with_context(|| format!("there is no {name}"))
    };
    let only = |row: &Value, names: &[&str]| -> Value {
        let fields = names.iter().filter_map(|&name| {
            let value = row.get(name)?;
            Some((name.to_owned(), value.clone()))
        });
        Value::Object(fields.collect())
    };
    let waiting: Vec<_> = rows(&tasks, "tasks")?
        .iter()
        .filter(|task| task["state"] == "waiting-for-review" || task["is_stuck"] == true)
        .map(|task| {
            let named = ["id", "title", "project", "state", "holder", "is_stuck"];
            only(task, &[&named[..], &["is_holder_silent"]].concat())
        })
        .collect();
    let workers = rows(&workers, "workers")?;
    let of = |is_one: &dyn Fn(&&Value) -> bool, names: &[&str]| -> Vec<Value> {
        let found = workers.iter().filter(is_one);
        found.map(|worker| only(worker, names)).collect()
    };
    let silent = of(
        &|worker| worker["is_silent"] == true,
        &["name", "task_id", "last_check_in_at_ms"],
    );
    let unavailable = of(
        &|worker| worker["standing"] == "pending" || worker["standing"] == "port_taken",
        &["name", "standing", "port"],
    );
    let free = of(
        &|worker| worker["standing"] == "live" && worker["task_id"].is_null(),
        &["name"],
    );
    let free: Vec<_> = free.iter().map(|worker| &worker["name"]).collect();
    let unseen = rows(&refusals, "refusals")?;
    let unseen = unseen
        .iter()
        .filter(|row| row["group"] == "boundary" && row["is_seen"] == false)
        .count();
    Ok(json!({
        "needs_you": {
            "all_tasks": waiting.len(),
            "tasks": waiting,
            "all_silent_workers": silent.len(),
            "silent_workers": silent,
            "all_unavailable_workers": unavailable.len(),
            "unavailable_workers": unavailable,
            "unseen_refusals": unseen,
        },
        "counts": {
            "waiting_for_you": waiting.len(),
            "all_free_workers": free.len(),
            "free_workers": free,
            "unseen_refusals": unseen,
        },
    }))
}

fn compare(home: &BrigHome) -> Result<Value> {
    let mut status = read(home, &["status", "--json"])?;
    let tasks = status.pointer_mut("/needs_you/tasks");
    let tasks = tasks.and_then(Value::as_array_mut).context("no tasks")?;
    tasks.sort_by_key(|task| task["id"].as_i64());
    let [needs_you, counts] = ["needs_you", "counts"].map(|name| status.get(name));
    let said = json!({ "needs_you": needs_you, "counts": counts });
    assert_eq!(said, the_same_as_the_lists_say(home)?);
    let text = home.brig(["status"]).assert().code(0);
    let text = String::from_utf8(text.get_output().stdout.clone())?;
    for printed in [status.to_string(), text] {
        for written in ["written by a worker", "card-data", "named-by-a-worker"] {
            assert!(!printed.to_lowercase().contains(written), "{printed}");
        }
    }
    Ok(status)
}

fn says_stuck(home: &BrigHome, runtime: &Runtime, name: &str, task: i64) -> Result<()> {
    let access = home.path().join("access").join(format!("{name}.json"));
    runtime.block_on(async {
        let mut worker = CallingWorker::connect(&LiveWorker::with_access(&access)?).await?;
        worker.is_stuck(task).await?;
        worker.asks_for_what_it_may_not_read().await
    })
}

#[test]
fn status_says_what_the_lists_say_in_every_scenario() {
    for scenario in SCENARIOS {
        let home = new_home().unwrap();
        build_scenario(scenario, home.paths()).unwrap();
        let mut coordinator = home.start_coordinator_with_set_clock().unwrap();
        compare(&home).unwrap();
        coordinator.pass(QUIET).unwrap();
        compare(&home).unwrap();
    }
}

#[test]
fn everything_that_can_need_the_operator_is_listed_at_once() {
    let home = new_home().unwrap();
    build_scenario("in-progress", home.paths()).unwrap();
    let workers = {
        let _coordinator = home.start_coordinator().unwrap();
        read(&home, &["worker", "list", "--json"]).unwrap()
    };
    let workers = workers["workers"].as_array().unwrap();
    let grace = workers.iter().find(|worker| worker["name"] == "grace");
    let port = grace.unwrap()["port"].as_u64().unwrap();
    let port = u16::try_from(port).unwrap();
    let _taken = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    let mut coordinator = home.start_coordinator_with_set_clock().unwrap();
    let runtime = Runtime::new().unwrap();
    says_stuck(&home, &runtime, "shop-3", 5).unwrap();
    says_stuck(&home, &runtime, "shop-4", 6).unwrap();
    coordinator.pass(QUIET).unwrap();
    let status = compare(&home).unwrap();
    let counts = json!({
        "waiting_for_you": 2,
        "free_workers": [],
        "all_free_workers": 0,
        "unseen_refusals": 2,
    });
    assert_eq!(status["counts"], counts);
    home.brig(["status"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Needs you:
  2 Tasks wait for you
    6  review first and stuck, held by shop-4  shop  Retry failed webhooks
    5  stuck, held by shop-3, silent           shop  Shrink the bundle of the cart page, which [..]
  6 Workers are silent
    ada     holds Task 2, last check-in: [..]
    shop-1  holds Task 3, last check-in: [..]
    shop-2  holds Task 4, last check-in: [..]
    shop-3  holds Task 5, last check-in: [..]
    shop-5  holds Task 9, last check-in: [..]
    shop-6  holds Task 10, last check-in: [..]
  2 Workers can take no Task
    grace  port [..] taken
    mary   unfinished
  2 rows of Refusals that you have not seen

Version: [VERSION] ([COMMIT])
Protocol version: 20
Up for: 16m[..]
Alerts: [..]
Lead's skills: not installed: run `brig skill install`
Waiting for you: 2
Free Workers: none
Refusals not seen: 2

"#]])
        .stderr_eq("");
}
