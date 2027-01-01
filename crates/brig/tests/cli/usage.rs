use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use brig_coordinator::{Clock, Coordinator, with_coordinator};
use brig_domain::UsageRow;
use brig_testkit::{
    BrigHome, CallingWorker, NEVER_KEPT, add_usage, build_scenario, export_of, one_live_worker,
    request,
};
use jiff::Timestamp;
use snapbox::str;
use tokio::runtime::Runtime;

use crate::new_home;

fn home_with_usage() -> Result<BrigHome> {
    let home = new_home()?;
    build_scenario("usage", home.paths())?;
    Ok(home)
}

fn exported(home: &BrigHome, arguments: &[&str]) -> Result<String> {
    let arguments = ["usage", "export"].iter().chain(arguments);
    let output = home.brig(arguments).env("TZ", "Pacific/Auckland").assert();
    let output = output.code(0).stderr_eq("").get_output().stdout.clone();
    Ok(String::from_utf8(output)?)
}

fn ids(csv: &str) -> Vec<&str> {
    let rows = csv.lines().skip(1);
    rows.filter_map(|row| row.split(',').nth(5)).collect()
}

#[test]
fn every_request_is_a_line_of_csv() {
    let home = home_with_usage().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["usage", "export"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
worker,worker_id,requested_at,arrived_at,session_id,request_id,model,effort,speed,source,skill_name,agent_name,input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,duration_ms,list_price_estimate_usd
ada,1,2026-12-28T10:59:59.999Z,2026-12-28T11:01:00.000Z,00000000-0000-4000-8000-000000000001,req_1,claude-sonnet-5-6,,normal,quota_check,,,2,60,20000,30000,2500,0.000013
ada,1,2026-12-28T11:00:00.000Z,2026-12-28T11:01:00.000Z,00000000-0000-4000-8000-000000000001,req_2,claude-sonnet-5-6,medium,normal,repl_main_thread,,,2,60,20000,30000,2500,0.120000
grace,2,2026-12-28T11:30:00.250Z,2026-12-28T11:31:00.250Z,00000000-0000-4000-8000-000000000001,req_3,claude-sonnet-5-6,medium,normal,agent:builtin:Explore,code-review,Explore,2,60,20000,30000,2500,0.120000

"#]])
        .stderr_eq("");
}

#[test]
fn what_is_not_a_day_or_not_an_option_exits_2() {
    let home = new_home().unwrap();
    for arguments in [
        &["--since", "yesterday"][..],
        &["--until", "2026-02-30"],
        &["--project", "web"],
        &["--json"],
    ] {
        let arguments = ["usage", "export"].iter().chain(arguments);
        home.brig(arguments).assert().code(2).stdout_eq("");
    }
}

#[test]
fn the_days_are_those_of_the_operators_time_zone_and_both_are_in_it() {
    let home = home_with_usage().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for (arguments, expected) in [
        (&[][..], &["req_1", "req_2", "req_3"][..]),
        (&["--since", "2026-12-29"], &["req_2", "req_3"]),
        (&["--until", "2026-12-28"], &["req_1"]),
        (&["--until", "2026-12-29"], &["req_1", "req_2", "req_3"]),
        (
            &["--since", "2026-12-29", "--until", "2026-12-29"],
            &["req_2", "req_3"],
        ),
        (&["--since", "2026-12-30"], &[]),
        (&["--until", "9999-12-31"], &["req_1", "req_2", "req_3"]),
    ] {
        let csv = exported(&home, arguments).unwrap();
        assert_eq!(ids(&csv), expected, "{arguments:?}");
    }
}

#[test]
fn more_rows_than_a_page_are_all_written_and_none_twice() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let at: Timestamp = "2026-12-28T11:00:00Z".parse().unwrap();
    let rows = (0..2_001).map(|id| UsageRow {
        agent_name: Some("-2[1m]".into()),
        ..request(&id.to_string(), at)
    });
    let (_, clock) = Clock::set_at(at);
    let add =
        async |coordinator: &Coordinator| add_usage(coordinator, worker.id, rows.collect()).await;
    Runtime::new()
        .unwrap()
        .block_on(with_coordinator(home.paths(), clock, async |coordinator| {
            add(coordinator).await
        }))
        .unwrap()
        .unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let csv = exported(&home, &[]).unwrap();
    let expected: Vec<_> = (0..2_001).map(|id| id.to_string()).collect();
    assert_eq!(ids(&csv), expected);
    assert!(csv.lines().skip(1).all(|row| row.contains(",'-2[1m],")));
}

fn files_with(text: &str, directory: &Path) -> Result<Vec<PathBuf>> {
    let mut found = vec![];
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            found.extend(files_with(text, &path)?);
        } else if path.is_file() {
            let bytes = fs::read(&path)?;
            let mut windows = bytes.windows(text.len());
            if windows.any(|window| window == text.as_bytes()) {
                found.push(path);
            }
        }
    }
    Ok(found)
}

#[test]
fn nothing_but_the_listed_fields_is_kept_logged_or_answered() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let at: Timestamp = "2026-12-28T11:00:00Z".parse().unwrap();
    let email = NEVER_KEPT[0].1;
    let in_a_listed_field = UsageRow {
        model: email.into(),
        ..request("req_2", at)
    };
    let coordinator = home.start_coordinator().unwrap();
    let answers = Runtime::new().unwrap().block_on(async {
        let mut claude_code = CallingWorker::connect(&worker).await.unwrap();
        let sent = export_of(&[request("req_1", at), in_a_listed_field]);
        claude_code.exports_usage(sent).await.unwrap();
        let too_long = vec![request("req_3", at); 3_000];
        claude_code
            .exports_usage(export_of(&too_long))
            .await
            .unwrap_err()
    });
    let answers = format!("{answers:?}");
    let csv = exported(&home, &[]).unwrap();
    assert_eq!(ids(&csv), ["req_1"]);
    let refusals = home.brig(["refusal", "list"]).assert().code(0);
    let refusals = String::from_utf8_lossy(&refusals.get_output().stdout).into_owned();
    assert!(refusals.contains("Export"), "{refusals}");
    let log = coordinator.log().unwrap();
    assert!(log.contains("began to drop some of a Worker's Usage"));
    for (key, value) in NEVER_KEPT {
        for text in [key, value] {
            for shown in [&csv, &log, &answers, &refusals] {
                assert!(!shown.contains(text), "{text} is in {shown}");
            }
            let files = files_with(text, home.path()).unwrap();
            assert_eq!(files, Vec::<PathBuf>::new(), "{text}");
        }
    }
}
