use anyhow::{Context, Result};
use snapbox::str;

use crate::new_home;
use brig_testkit::{BrigHome, build_scenario};

fn home_with_every_stage() -> Result<BrigHome> {
    let home = new_home()?;
    build_scenario("usage-by-stage", home.paths())?;
    Ok(home)
}

#[test]
fn a_task_worked_twice_shows_every_stage_and_bucket() {
    let home = home_with_every_stage().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["usage", "show", "1"])
        .env("TZ", "Pacific/Auckland")
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
                            REQUESTS  INPUT  OUTPUT  CACHE READ  CACHE WRITE  ESTIMATE  MODELS
Worker ada (id 1), from 2026-12-29 01:02:00 to 2026-12-29 01:06:00
  plan                             1      2      62       20000        30000  0.120002  claude-sonnet-5-6 medium
  waiting for the Operator         0      0       0           0            0  0.000000
  no Move followed                 1      2      63       20000        30000  0.120003  claude-sonnet-5-6 medium
Worker ada (id 2), from 2026-12-29 01:06:00 to 2026-12-29 02:03:00
  plan                             1      2      64       20000        30000  0.120004  claude-sonnet-5-6 medium
  implement api                    3      6     199       60000        90000  0.360019  claude-sonnet-5-6 medium
  implement page                   1      2      74       20000        30000  0.120014  claude-sonnet-5-6 medium
  checks api                       2      4     136       40000        60000  0.240016  claude-sonnet-5-6 medium
  checks page                      1      2      75       20000        30000  0.120015  claude-sonnet-5-6 medium
  self-review api                  4      8     286       80000       120000  0.480046  claude-sonnet-5-6 medium
    code-review                    1      2      71       20000        30000  0.120011  claude-sonnet-5-6 medium
    security-review                1      2      72       20000        30000  0.120012  claude-sonnet-5-6 medium
    the rest                       2      4     143       40000        60000  0.240023  claude-sonnet-5-6 medium
  self-review page                 2      4     153       40000        60000  0.240033  claude-sonnet-5-6 medium
    brig-review-interface          1      2      77       20000        30000  0.120017  claude-sonnet-5-6 medium
    code-review                    1      2      76       20000        30000  0.120016  claude-sonnet-5-6 medium
    the rest                       0      0       0           0            0  0.000000
  verdict                          1      2      78       20000        30000  0.120018  claude-sonnet-5-6 medium
  open                             2      4     161       40000        60000  0.240041  claude-haiku-4-5, claude-sonnet-5-6 medium
  waiting for the Operator         1      2      79       20000        30000  0.120019  claude-sonnet-5-6 medium
  no Move followed                 0      0       0           0            0  0.000000
Total                             20     40    1430      400000       600000  2.400230  claude-sonnet-5-6 medium, claude-haiku-4-5

These are the Workers' own figures. The estimate is in US dollars at list price and is not a charge
Not counted: what a Worker sent once it no longer held the Task, such as its closing answer
Not counted: the Lead's and the Operator's own sessions
The Coordinator was down between 2026-12-29 01:10:00 and 2026-12-29 01:31:00, in implement api of Worker ada (id 2)
Usage may be missing from then, and from some time after each start, until Claude Code reached the Coordinator again

"#]])
        .stderr_eq("");
}

#[test]
fn a_report_task_has_two_stages() {
    let home = home_with_every_stage().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["usage", "show", "2"])
        .env("TZ", "Pacific/Auckland")
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
                            REQUESTS  INPUT  OUTPUT  CACHE READ  CACHE WRITE  ESTIMATE  MODELS
Worker grace, from 2026-12-29 02:05:00 to 2026-12-29 02:09:00
  plan                             1      2     111       20000        30000  0.120051  claude-sonnet-5-6 medium
  report                           1      2     112       20000        30000  0.120052  claude-sonnet-5-6 medium
  waiting for the Operator         0      0       0           0            0  0.000000
  no Move followed                 0      0       0           0            0  0.000000
Total                              2      4     223       40000        60000  0.240103  claude-sonnet-5-6 medium

These are the Workers' own figures. The estimate is in US dollars at list price and is not a charge
Not counted: what a Worker sent once it no longer held the Task, such as its closing answer
Not counted: the Lead's and the Operator's own sessions

"#]])
        .stderr_eq("");
}

#[test]
fn a_task_opened_unread_waits_for_no_one_and_keeps_the_request_that_opened_it() {
    let home = home_with_every_stage().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["usage", "show", "3"])
        .env("TZ", "Pacific/Auckland")
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
                            REQUESTS  INPUT  OUTPUT  CACHE READ  CACHE WRITE  ESTIMATE  MODELS
Worker ada, from 2026-12-29 02:09:00 to 2026-12-29 02:13:00
  plan                             0      0       0           0            0  0.000000
  implement age                    1      2     121       20000        30000  0.120061  claude-sonnet-5-6 medium
  checks age                       0      0       0           0            0  0.000000
  self-review age                  0      0       0           0            0  0.000000
  verdict                          0      0       0           0            0  0.000000
  open                             2      4     245       40000        60000  0.240125  claude-sonnet-5-6 medium
  waiting for the Operator         0      0       0           0            0  0.000000
  no Move followed                 0      0       0           0            0  0.000000
Total                              3      6     366       60000        90000  0.360186  claude-sonnet-5-6 medium

These are the Workers' own figures. The estimate is in US dollars at list price and is not a charge
Not counted: what a Worker sent once it no longer held the Task, such as its closing answer
Not counted: the Lead's and the Operator's own sessions

"#]])
        .stderr_eq("");
}

#[test]
fn a_task_that_may_be_opened_and_is_not_yet_waits_for_no_one() {
    let home = home_with_every_stage().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["usage", "show", "4"])
        .env("TZ", "Pacific/Auckland")
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
                            REQUESTS  INPUT  OUTPUT  CACHE READ  CACHE WRITE  ESTIMATE  MODELS
Worker ada, from 2026-12-29 02:16:00 and still at it
  plan                             0      0       0           0            0  0.000000
  implement limit                  1      2     125       20000        30000  0.120065  claude-sonnet-5-6 medium
  checks limit                     0      0       0           0            0  0.000000
  self-review limit                0      0       0           0            0  0.000000
  verdict                          0      0       0           0            0  0.000000
  waiting for the Operator         0      0       0           0            0  0.000000
  no Move followed                 1      2     126       20000        30000  0.120066  claude-sonnet-5-6 medium
Total                              2      4     251       40000        60000  0.240131  claude-sonnet-5-6 medium

These are the Workers' own figures. The estimate is in US dollars at list price and is not a charge
Not counted: the Lead's and the Operator's own sessions
The Coordinator was down between 2026-12-29 02:20:00 and [..], in no Move followed of Worker ada
Usage may be missing from then, and from some time after each start, until Claude Code reached the Coordinator again

"#]])
        .stderr_eq("");
}

#[test]
fn json_has_every_number() {
    let home = home_with_every_stage().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["usage", "show", "2", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "task_id": 2,
  "claims": [
    {
      "worker": "grace",
      "worker_id": 3,
      "brig_worker_version": "[VERSION]",
      "kit_hash": "0000000000000000000000000000000000000000000000000000000000000000",
      "claimed_at_ms": 1798463100000,
      "ended_at_ms": 1798463340000,
      "lines": [
        {
          "stage": "plan",
          "requests": 1,
          "input_tokens": 2,
          "output_tokens": 111,
          "cache_read_tokens": 20000,
          "cache_write_tokens": 30000,
          "estimate_usd_micros": 120051,
          "models": [
            {
              "model": "claude-sonnet-5-6",
              "effort": "medium",
              "requests": 1
            }
          ],
          "more_models": 0
        },
        {
          "stage": "report",
          "requests": 1,
          "input_tokens": 2,
          "output_tokens": 112,
          "cache_read_tokens": 20000,
          "cache_write_tokens": 30000,
          "estimate_usd_micros": 120052,
          "models": [
            {
              "model": "claude-sonnet-5-6",
              "effort": "medium",
              "requests": 1
            }
          ],
          "more_models": 0
        },
        {
          "stage": "waiting-for-operator",
          "requests": 0,
          "input_tokens": 0,
          "output_tokens": 0,
          "cache_read_tokens": 0,
          "cache_write_tokens": 0,
          "estimate_usd_micros": 0,
          "models": [],
          "more_models": 0
        },
        {
          "stage": "no-move-followed",
          "requests": 0,
          "input_tokens": 0,
          "output_tokens": 0,
          "cache_read_tokens": 0,
          "cache_write_tokens": 0,
          "estimate_usd_micros": 0,
          "models": [],
          "more_models": 0
        }
      ],
      "coordinator_down": []
    }
  ],
  "total": {
    "requests": 2,
    "input_tokens": 4,
    "output_tokens": 223,
    "cache_read_tokens": 40000,
    "cache_write_tokens": 60000,
    "estimate_usd_micros": 240103,
    "models": [
      {
        "model": "claude-sonnet-5-6",
        "effort": "medium",
        "requests": 2
      }
    ],
    "more_models": 0
  }
}

"#]])
        .stderr_eq("");
}

#[test]
fn a_task_with_no_usage_says_so() {
    let home = new_home().unwrap();
    build_scenario("all-tasks", home.paths()).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for (id, expected) in [
        ("1", "No Usage has come in for this Task\n"),
        ("2", "No Worker has held this Task, so it has no Usage\n"),
    ] {
        let shown = home.brig(["usage", "show", id]).assert();
        shown.code(0).stdout_eq(expected).stderr_eq("");
    }
    let unknown = home.brig(["usage", "show", "99"]).assert().code(1);
    let refusal = "error: the Coordinator refused: there is no Task 99\n";
    unknown.stdout_eq("").stderr_eq(refusal);
}

const COLUMNS: [&str; 10] = [
    "request_id",
    "worker_id",
    "project",
    "task",
    "repository",
    "stage",
    "change",
    "round",
    "brig_worker_version",
    "kit_hash",
];

fn exported(home: &BrigHome, arguments: &[&str]) -> Result<Vec<String>> {
    let output = home.brig(["usage", "export"]).args(arguments).assert();
    let output = output.code(0).stderr_eq("");
    let csv = String::from_utf8_lossy(&output.get_output().stdout).into_owned();
    let mut lines = csv.lines().map(|line| line.split(',').collect::<Vec<_>>());
    let heads = lines.next().context("the CSV has no first line")?;
    let rows = lines.map(|cells| {
        let cell = |name| {
            let named = heads.iter().zip(&cells).find(|(head, _)| **head == name);
            named.map(|(_, cell)| *cell).context(name)
        };
        let cells: Result<Vec<_>> = COLUMNS.into_iter().map(cell).collect();
        Ok(cells?.join(","))
    });
    rows.collect()
}

#[test]
fn every_row_of_the_csv_says_what_it_was_spent_on() {
    let home = home_with_every_stage().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let all = exported(&home, &[]).unwrap();
    let shown = format!("{}\n", all.join("\n"));
    let shown = shown.replace(env!("CARGO_PKG_VERSION"), "VERSION");
    snapbox::assert_data_eq!(
        shown,
        str![[r#"
req_01,1,,,brig,no-task-held,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_02,1,web,1,brig,plan,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_03,1,web,1,brig,no-move-followed,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_04,2,web,1,brig,plan,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_05,2,web,1,brig,implement,api,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_06,2,web,1,brig,implement,api,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_07,2,web,1,brig,checks,api,1,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_08,2,web,1,brig,implement,api,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_09,2,web,1,brig,checks,api,2,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_10,2,web,1,brig,self-review,api,2,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_11,2,web,1,brig,self-review,api,2,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_12,2,web,1,brig,self-review,api,2,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_13,2,web,1,brig,self-review,api,2,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_14,2,web,1,brig,implement,page,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_15,2,web,1,brig,checks,page,1,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_16,2,web,1,brig,self-review,page,1,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_17,2,web,1,brig,self-review,page,1,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_18,2,web,1,brig,verdict,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_19,2,web,1,brig,waiting-for-operator,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_20,2,web,1,brig,open,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_21,2,web,1,brig,open,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_22,2,,,brig,no-task-held,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_51,3,research,2,,plan,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_52,3,research,2,,report,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_61,2,web,3,brig,implement,age,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_62,2,web,3,brig,open,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_63,2,web,3,brig,open,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_64,2,,,brig,no-task-held,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_65,2,web,4,brig,implement,limit,,VERSION,0000000000000000000000000000000000000000000000000000000000000000
req_66,2,web,4,brig,no-move-followed,,,VERSION,0000000000000000000000000000000000000000000000000000000000000000

"#]]
    );

    let of_task = |task: &str| {
        let rows = all.iter().filter(|row| row.split(',').nth(3) == Some(task));
        rows.cloned().collect::<Vec<_>>()
    };
    assert_eq!(exported(&home, &["--task", "1"]).unwrap(), of_task("1"));
    let of_web = [of_task("1"), of_task("3"), of_task("4")].concat();
    assert_eq!(exported(&home, &["--project", "web"]).unwrap(), of_web);
    assert_eq!(
        exported(&home, &["--project", "research"]).unwrap(),
        of_task("2")
    );
    let both = ["--project", "web", "--task"];
    assert_eq!(
        exported(&home, &[&both[..], &["1"]].concat()).unwrap(),
        of_task("1")
    );
    let none = Vec::<String>::new();
    assert_eq!(
        exported(&home, &[&both[..], &["2"]].concat()).unwrap(),
        none
    );
    let another_day = ["--task", "1", "--since", "2026-12-31"];
    assert_eq!(exported(&home, &another_day).unwrap(), none);
    for (arguments, refusal) in [
        (["--project", "shop"], "there is no Project named `shop`"),
        (["--task", "99"], "there is no Task 99"),
    ] {
        let refused = home.brig(["usage", "export"]).args(arguments).assert();
        let refusal = format!("error: the Coordinator refused: {refusal}\n");
        refused.code(1).stdout_eq("").stderr_eq(refusal);
    }
}
