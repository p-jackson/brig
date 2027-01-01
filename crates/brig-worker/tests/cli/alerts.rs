use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::Result;
use brig_testkit::{BrigHome, live_workers_with_no_repository};

use crate::{add_report, brig_worker, new_home, run_as, start_with_a_project};

const PATIENCE: Duration = Duration::from_secs(20);

pub fn sent_in_the_end(home: &BrigHome, expected: &[[&str; 2]]) -> Result<()> {
    let deadline = Instant::now() + PATIENCE;
    while home.sent_alerts()?.len() < expected.len() && Instant::now() < deadline {
        sleep(Duration::from_millis(10));
    }
    assert_eq!(home.sent_alerts()?, expected);
    Ok(())
}

#[test]
fn the_operator_is_told_what_happened_and_nothing_that_a_worker_sent() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    let coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into {body}", &[]);
    run_as(&home, ada, &["next"]).code(0);
    let stuck = ["stuck", "--task", "1", "--reason", "Mallory was here"];
    run_as(&home, ada, &stuck).code(0);
    let of_ada = ["Brig: Worker stuck", "ada · Look into {body}"];
    sent_in_the_end(&home, &[of_ada]).unwrap();

    let url = format!("http://127.0.0.1:{}", ada.port);
    for token in ["mallory", "was-here"] {
        let hello = brig_worker(&home, &url, token).arg("hello");
        hello.assert().code(1);
    }
    let token_check_failed = ["Brig: token check failed", "ada"];
    sent_in_the_end(&home, &[of_ada, token_check_failed]).unwrap();

    drop(coordinator);
    let coordinator = home.start_coordinator().unwrap();
    home.brig(["alert", "test"]).assert().code(0);
    let sample = ["Brig: sample Alert", "This is how an Alert reaches you"];
    sent_in_the_end(&home, &[of_ada, token_check_failed, sample]).unwrap();
    assert!(!coordinator.log().unwrap().contains("allory"));
}

#[test]
fn a_silent_worker_is_told_without_waiting_for_it() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    let mut coordinator = home.start_coordinator_with_set_clock().unwrap();
    home.brig(["project", "add", "web"]).assert().code(0);
    add_report(&home, "Look into caching", &[]);
    run_as(&home, ada, &["next"]).code(0);
    coordinator.pass(Duration::from_mins(15)).unwrap();
    let silent = [
        "Brig: Worker silent",
        "ada · Look into caching · no check-in for 15 minutes",
    ];
    sent_in_the_end(&home, &[silent]).unwrap();
}
