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
    exported_in("Pacific/Auckland", home, arguments)
}

fn exported_in(time_zone: &str, home: &BrigHome, arguments: &[&str]) -> Result<String> {
    let arguments = ["usage", "export"].iter().chain(arguments);
    let output = home.brig(arguments).env("TZ", time_zone).assert();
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
worker,worker_id,requested_at,arrived_at,session_id,request_id,model,effort,speed,source,skill_name,agent_name,input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,duration_ms,list_price_estimate_usd,project,task,repository,stage,change,round,brig_worker_version,kit_hash
ada,1,2026-12-28T10:59:59.999Z,2026-12-28T11:01:00.000Z,00000000-0000-4000-8000-000000000001,req_1,claude-sonnet-5-6,,normal,quota_check,,,2,60,20000,30000,2500,0.000013,,,,no-task-held,,,[VERSION],0000000000000000000000000000000000000000000000000000000000000000
ada,1,2026-12-28T11:00:00.000Z,2026-12-28T11:01:00.000Z,00000000-0000-4000-8000-000000000001,req_2,claude-sonnet-5-6,medium,normal,repl_main_thread,,,2,60,20000,30000,2500,0.120000,,,,no-task-held,,,[VERSION],0000000000000000000000000000000000000000000000000000000000000000
grace,2,2026-12-28T11:30:00.250Z,2026-12-28T11:31:00.250Z,00000000-0000-4000-8000-000000000001,req_3,claude-sonnet-5-6,medium,normal,agent:builtin:Explore,code-review,Explore,2,60,20000,30000,2500,0.120000,,,,no-task-held,,,[VERSION],0000000000000000000000000000000000000000000000000000000000000000

"#]])
        .stderr_eq("");
}

#[test]
fn what_is_not_a_day_or_not_an_option_exits_2() {
    let home = new_home().unwrap();
    for arguments in [
        &["--since", "yesterday"][..],
        &["--until", "2026-02-30"],
        &["--task", "one"],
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

fn home_with(rows: Vec<UsageRow>) -> Result<BrigHome> {
    let home = new_home()?;
    let worker = one_live_worker(home.paths())?;
    let (_, clock) = Clock::set_at("2026-12-28T11:00:00Z".parse()?);
    let add = async |coordinator: &Coordinator| add_usage(coordinator, worker.id, rows).await;
    Runtime::new()?.block_on(with_coordinator(home.paths(), clock, async |coordinator| {
        add(coordinator).await
    }))??;
    Ok(home)
}

#[test]
fn a_day_when_the_clocks_change_is_as_long_as_it_was() {
    let requests = [
        ("short-before", "2026-09-26T11:59:59.999Z"),
        ("short-first", "2026-09-26T12:00:00Z"),
        ("short-last", "2026-09-27T10:59:59.999Z"),
        ("short-after", "2026-09-27T11:00:00Z"),
        ("long-before", "2026-04-04T10:59:59.999Z"),
        ("long-first", "2026-04-04T11:00:00Z"),
        ("long-last", "2026-04-05T11:59:59.999Z"),
        ("long-after", "2026-04-05T12:00:00Z"),
        ("no-midnight-before", "2026-09-06T03:59:59.999Z"),
        ("no-midnight-first", "2026-09-06T04:00:00Z"),
        ("no-midnight-last", "2026-09-07T02:59:59.999Z"),
        ("no-midnight-after", "2026-09-07T03:00:00Z"),
    ];
    let rows = requests.map(|(id, at)| request(id, at.parse().unwrap()));
    let home = home_with(rows.into()).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for (time_zone, day, expected) in [
        (
            "Pacific/Auckland",
            "2026-09-27",
            ["short-first", "short-last"],
        ),
        (
            "Pacific/Auckland",
            "2026-04-05",
            ["long-first", "long-last"],
        ),
        (
            "America/Santiago",
            "2026-09-06",
            ["no-midnight-first", "no-midnight-last"],
        ),
    ] {
        let csv = exported_in(time_zone, &home, &["--since", day, "--until", day]);
        assert_eq!(ids(&csv.unwrap()), expected, "{day} in {time_zone}");
    }
}

#[test]
fn what_was_dropped_is_told_beside_the_csv_and_logged_once() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let at: Timestamp = "2026-12-28T11:00:00Z".parse().unwrap();
    let bad = UsageRow {
        model: "not a model".into(),
        ..request("req_1", at)
    };
    Runtime::new().unwrap().block_on(async {
        let mut claude_code = CallingWorker::connect(&worker).await.unwrap();
        for _ in 0..3 {
            let sent = export_of(std::slice::from_ref(&bad));
            claude_code.exports_usage(sent).await.unwrap();
        }
    });
    let output = home.brig(["usage", "export"]).assert().code(0);
    let output = output.get_output();
    assert_eq!(String::from_utf8_lossy(&output.stdout).lines().count(), 1);
    let told = String::from_utf8_lossy(&output.stderr);
    let expected = "warning: in all, 3 requests of Worker brig-1 could not be kept because of model: they came in from ";
    assert!(told.starts_with(expected), "{told}");
    assert_eq!(told.lines().count(), 1);
    assert!(!told.contains("days"), "{told}");
    for (arguments, is_told) in [
        (["--until", "2020-01-01"], true),
        (["--since", "2020-01-01"], true),
        (["--since", "9999-01-01"], false),
    ] {
        let output = home.brig(["usage", "export"]).args(arguments).assert();
        let told = String::from_utf8_lossy(&output.code(0).get_output().stderr).into_owned();
        let ending = ", counted over all it ever sent and not only what was asked for\n";
        assert_eq!(told.ends_with(ending), is_told, "{arguments:?}: {told}");
        assert_eq!(told.is_empty(), !is_told);
    }
    let log = coordinator.log().unwrap();
    assert_eq!(log.matches("began to drop").count(), 1, "{log}");
}

#[test]
fn more_rows_than_a_page_are_all_written_and_none_twice() {
    let at: Timestamp = "2026-12-28T11:00:00Z".parse().unwrap();
    let rows = (0..2_001).map(|id| UsageRow {
        agent_name: Some("-2[1m]".into()),
        ..request(&id.to_string(), at)
    });
    let home = home_with(rows.collect()).unwrap();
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
    let export = home.brig(["usage", "export"]).assert().code(0);
    let csv = String::from_utf8_lossy(&export.get_output().stdout);
    let warnings = String::from_utf8_lossy(&export.get_output().stderr);
    assert_eq!(ids(&csv), ["req_1"]);
    let refusals = home.brig(["refusal", "list"]).assert().code(0);
    let refusals = String::from_utf8_lossy(&refusals.get_output().stdout).into_owned();
    assert!(refusals.contains("Export"), "{refusals}");
    let log = coordinator.log().unwrap();
    assert!(log.contains("began to drop some of a Worker's Usage"));
    for (key, value) in NEVER_KEPT {
        for text in [key, value] {
            for shown in [&*csv, &*warnings, &*log, &*answers, &*refusals] {
                assert!(!shown.contains(text), "{text} is in {shown}");
            }
            let files = files_with(text, home.path()).unwrap();
            assert_eq!(files, Vec::<PathBuf>::new(), "{text}");
        }
    }
}
