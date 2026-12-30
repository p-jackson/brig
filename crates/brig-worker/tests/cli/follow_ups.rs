use std::fs;

use anyhow::{Context, Result};
use brig_testkit::{BrigHome, LiveWorker, RunningCoordinator, live_workers_with_no_repository};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::{add_report, new_home, run_as, start_with_a_project};

const CACHE: &str = "- The cache is never emptied\n";
const NAMES: &str = "- Two flags have one name\n";

struct Started {
    home: BrigHome,
    ada: LiveWorker,
    _coordinator: RunningCoordinator,
}

impl Started {
    fn new() -> Result<Self> {
        let home = new_home()?;
        let mut workers = live_workers_with_no_repository(home.paths(), &["ada"])?;
        let ada = workers.pop().context("ada was not registered")?;
        let coordinator = start_with_a_project(&home)?;
        add_report(&home, "Look into caching", &[]);
        for (name, text) in [("cache.md", CACHE), ("names.md", NAMES)] {
            fs::write(home.path().join(name), text)?;
        }
        Ok(Self {
            home,
            ada,
            _coordinator: coordinator,
        })
    }

    fn with_two_follow_ups() -> Result<Self> {
        let started = Self::new()?;
        started.ada(&["next"]).code(0);
        for name in ["cache.md", "names.md"] {
            started.attach("follow-up", name).code(0);
        }
        Ok(started)
    }

    fn ada(&self, arguments: &[&str]) -> OutputAssert {
        run_as(&self.home, &self.ada, arguments)
    }

    fn attach(&self, label: &str, name: &str) -> OutputAssert {
        let file = self.home.path().join(name);
        let file = file.to_str().unwrap_or_default();
        self.ada(&["attach", "--task", "1", "--label", label, file])
    }

    fn brig(&self, arguments: &[&str]) -> OutputAssert {
        self.home.brig(arguments).assert().code(0).stderr_eq("")
    }

    fn refused(&self, arguments: &[&str], why: &str) {
        self.home
            .brig(arguments)
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(format!("error: the Coordinator refused: {why}\n"));
    }
}

#[test]
fn a_follow_up_is_handed_in_at_any_stage_until_the_task_is_complete() {
    let started = Started::new().unwrap();
    started.ada(&["next"]).code(0);
    started
        .attach("follow-up", "cache.md")
        .code(0)
        .stdout_eq("accepted\nAttachment: 1\n");
    started.attach("plan", "cache.md").code(0);
    started
        .ada(&["plan", "--task", "1", "--plan", "1"])
        .code(1)
        .stdout_eq(str![[r#"
refused: out of order: the Attachment does not have the label this Move needs
Accepted next: plan

"#]]);
    started.ada(&["plan", "--task", "1", "--plan", "2"]).code(0);
    started
        .attach("follow-up", "names.md")
        .code(0)
        .stdout_eq("accepted\nAttachment: 3\n");
    started.ada(&["task", "1"]).code(0).stdout_eq(str![[r#"
...
Attachments:
  1  follow-up  by ada
  2  plan  by ada
  3  follow-up  by ada
...
"#]]);
    started.attach("report", "cache.md").code(0);
    started
        .ada(&["report", "--task", "1", "--report", "4"])
        .code(0);
    started.attach("follow-up", "names.md").code(1).stdout_eq(
        "refused: out of order: this Worker holds no Task: `brig-worker next` asks for one\n",
    );
}

#[test]
fn the_host_side_lists_follow_ups_and_reads_one_in_a_marked_block() {
    let started = Started::with_two_follow_ups().unwrap();
    started.brig(&["follow-up", "list"]).stdout_eq(str![[r#"
1  not dealt with  on Task 1  by ada
2  not dealt with  on Task 1  by ada

"#]]);
    started
        .brig(&["task", "attachment", "1"])
        .stdout_eq(str![[r#"
Attachment 1: follow-up on Task 1
--- begin text by Worker ada, [..] ---
- The cache is never emptied
--- end text by Worker ada, [..] ---

"#]]);
    started.brig(&["follow-up", "done", "1"]).stdout_eq("");
    started.brig(&["follow-up", "list"]).stdout_eq(str![[r#"
2  not dealt with  on Task 1  by ada

"#]]);
    started
        .brig(&["follow-up", "list", "--all", "--project", "web"])
        .stdout_eq(str![[r#"
1  dealt with      on Task 1  by ada
2  not dealt with  on Task 1  by ada

"#]]);
    started.brig(&["follow-up", "undo", "1"]).stdout_eq("");
    started
        .brig(&["follow-up", "list", "--json"])
        .stdout_eq(str![[r#"
{
  "follow_ups": [
    {
      "id": 1,
      "task_id": 1,
      "worker": "ada",
      "is_dealt_with": false
    },
    {
      "id": 2,
      "task_id": 1,
      "worker": "ada",
      "is_dealt_with": false
    }
  ]
}

"#]]);
    started.brig(&["task", "history", "1"]).stdout_eq(str![[r#"
[..]  socket  added Task 1 to Project web: Look into caching
[..]  socket  marked Follow-up 1 on Task 1 as dealt with
[..]  socket  marked Follow-up 1 on Task 1 as not dealt with

"#]]);
    started.refused(
        &["follow-up", "list", "--project", "nowhere"],
        "there is no Project named `nowhere`",
    );
    started.attach("plan", "cache.md").code(0);
    for command in ["done", "undo"] {
        started.refused(&["follow-up", command, "9"], "there is no Attachment 9");
        started.refused(
            &["follow-up", command, "3"],
            "Attachment 3 is a plan and not a Follow-up",
        );
    }
}

#[test]
fn a_task_from_a_follow_up_is_the_callers_own_words_and_marks_it() {
    let started = Started::with_two_follow_ups().unwrap();
    let from_the_first = [
        "task",
        "add",
        "--project",
        "web",
        "--kind",
        "report",
        "--title",
        "Empty the cache",
        "--follow-up",
        "1",
    ];
    started.refused(
        &from_the_first,
        "`description` is missing: a Task with no Ticket needs one",
    );
    let described = [&from_the_first[..], &["--description", "When?"]].concat();
    started.brig(&described).stdout_eq("2\n");
    started.brig(&["task", "show", "2"]).stdout_eq(str![[r#"
Task 2: Empty the cache
State: ready
Project: web
Kind: report
Priority: normal

When?

"#]]);
    started.refused(
        &described,
        "Follow-up 1 is dealt with already: undo that to add a Task from it",
    );
    let batch = "[[task]]\nkey = \"names\"\nproject = \"web\"\nkind = \"report\"\n\
                 title = \"Rename a flag\"\nticket = \"ENG-1\"\nfollow_up = 2\n";
    started
        .home
        .brig(["task", "add", "--file", "-"])
        .stdin(batch)
        .assert()
        .code(0)
        .stdout_eq("names  3\n");
    started.brig(&["follow-up", "list"]).stdout_eq("");
    started
        .brig(&["follow-up", "list", "--all"])
        .stdout_eq(str![[r#"
1  dealt with, became Task 2  on Task 1  by ada
2  dealt with, became Task 3  on Task 1  by ada

"#]]);
    started
        .brig(&["follow-up", "list", "--all", "--json"])
        .stdout_eq(str![[r#"
{
  "follow_ups": [
    {
      "id": 1,
      "task_id": 1,
      "worker": "ada",
      "is_dealt_with": true,
      "became_task_id": 2
    },
...
"#]]);
    started.brig(&["task", "history", "1"]).stdout_eq(str![[r#"
[..]  socket  added Task 1 to Project web: Look into caching
[..]  socket  marked Follow-up 1 on Task 1 as dealt with: it became Task 2
[..]  socket  marked Follow-up 2 on Task 1 as dealt with: it became Task 3

"#]]);
}
