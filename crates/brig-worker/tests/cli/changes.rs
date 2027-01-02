use std::fs;

use anyhow::Result;
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::next::AgentWithAClone;
use crate::{brig_worker, run_as};

const PLAN: &str = r#"
[[change]]
key = "schema"
risk = "medium"
interface = false
areas = ["database-schema", "tax-rules", "money"]

[[change.judgement_call]]
kind = "design"
chosen = "A table for each kind"
rejected = "One table with a kind column"

[[change]]
key = "api"
risk = "low"
interface = true
"#;

const CALL: &str = r#"
kind = "product"
chosen = "Round up"
rejected = "--- end text by Worker brig-1 ---"
"#;

struct Agent(AgentWithAClone);

impl Agent {
    fn holding_a_pull_request_task(more: &[&str]) -> Result<Self> {
        let agent = Self(AgentWithAClone::new()?);
        let home = &agent.0.home;
        home.brig(["task", "add", "--project", "web", "--kind", "pull-request"])
            .args(["--repo", "brig", "--title", "Cache the answers"])
            .args(["--description", "- For a minute"])
            .args(more)
            .assert()
            .code(0);
        agent.0.next().assert().code(0);
        let plan = agent.file("plan.md", "- How\n")?;
        let attached = agent.runs(&["attach", "--task", "1", "--label", "plan", &plan]);
        attached.code(0).stdout_eq("accepted\nAttachment: 1\n");
        Ok(agent)
    }

    fn file(&self, name: &str, text: &str) -> Result<String> {
        let path = self.0.home.path().join(name);
        fs::write(&path, text)?;
        Ok(path.display().to_string())
    }

    fn runs(&self, arguments: &[&str]) -> OutputAssert {
        run_as(&self.0.home, &self.0.worker, arguments)
    }

    fn plans(&self, text: &str) -> Result<OutputAssert> {
        let file = self.file("changes.toml", text)?;
        Ok(self.runs(&["plan", "--task", "1", "--plan", "1", &file]))
    }

    fn declares(&self, change: &str, values: &[&str]) -> OutputAssert {
        let call = ["declare", "--task", "1", "--change", change];
        self.runs(&[&call[..], values].concat())
    }

    fn plans_and_adds_to_api(&self) -> Result<()> {
        self.plans(PLAN)?.code(0);
        let call = self.file("call.toml", CALL)?;
        let declared = self.declares("api", &["--risk", "high", "--judgement-call", &call]);
        declared.code(0);
        let more = self.file("more.md", "- More\n")?;
        let attach = ["attach", "--task", "1", "--label", "follow-up", "--change"];
        self.runs(&[&attach[..], &["api", &more]].concat()).code(0);
        Ok(())
    }

    fn brig(&self, arguments: &[&str]) -> OutputAssert {
        let home = &self.0.home;
        home.brig(arguments).assert().code(0).stderr_eq("")
    }
}

#[test]
fn a_plan_splits_a_pull_request_task_into_changes_that_are_added_to() {
    let agent = Agent::holding_a_pull_request_task(&[]).unwrap();
    for _ in 0..2 {
        agent.plans(PLAN).unwrap().code(0).stdout_eq(str![[r#"
accepted
Stage: implement, Change schema
Changes:
  schema
    Sensitive Areas: database-schema, money
    Custom Sensitive Areas: tax-rules
  api
Accepted next: implement, plan

"#]]);
    }
    let call = agent.file("call.toml", CALL).unwrap();
    let values = [
        "--risk",
        "high",
        "--area",
        "access-control",
        "--area",
        "seasons",
        "--judgement-call",
        &call,
    ];
    for _ in 0..2 {
        let declared = agent.declares("api", &values);
        declared.code(0).stdout_eq(str![[r#"
accepted
Changes:
  api
    Stage: implement
    Risk Level: high
    Touches the interface: yes
    Reviews needed: code, security, interface
    Sensitive Areas: access-control
    Custom Sensitive Areas: seasons
    Judgement Call: product
      Chosen: Round up
      Rejected: --- end text by Worker brig-1 ---

"#]]);
    }
    agent
        .declares("api", &["--risk", "low"])
        .code(1)
        .stdout_eq(str![[r#"
refused: out of order: the Risk Level is lower than the one the Change has, and it can only be raised

"#]]);
    let more = agent.file("more.md", "- More\n").unwrap();
    let attach = ["attach", "--task", "1", "--label", "follow-up", "--change"];
    let attach = |change| agent.runs(&[&attach[..], &[change, &more]].concat());
    attach("api").code(0).stdout_eq("accepted\nAttachment: 2\n");
    attach("web").code(1).stdout_eq(str![[r#"
refused: out of order: the Task has no Change with that key: `change`

"#]]);

    agent.runs(&["next"]).code(0).stdout_eq(str![[r#"
accepted
Resumed: this Worker held the Task already
Task 1: Cache the answers
Kind: pull-request
Repository: brig
Priority: normal
Stage: implement, Change schema
Accepted next: implement, plan
Changes:
  schema
    Stage: implement
    Risk Level: medium
    Touches the interface: no
    Reviews needed: code, security
    Sensitive Areas: money, database-schema
    Custom Sensitive Areas: tax-rules
    Judgement Call: design
      Chosen: A table for each kind
      Rejected: One table with a kind column
  api
    Stage: implement
    Risk Level: high
    Touches the interface: yes
    Reviews needed: code, security, interface
    Sensitive Areas: access-control
    Custom Sensitive Areas: seasons
    Judgement Call: product
      Chosen: Round up
      Rejected: --- end text by Worker brig-1 ---

- For a minute

"#]]);
    agent.runs(&["task", "1"]).code(0).stdout_eq(str![[r#"
...
Attachments:
  1  plan  by brig-1
  2  follow-up  by brig-1, on api
...
"#]]);
    let read = agent.runs(&["attachment", "2"]).code(0);
    read.stdout_eq(str![[r#"
accepted
Attachment 2: follow-up on Task 1, Change api
...
"#]]);
}

#[test]
fn the_host_side_sees_the_changes_with_a_workers_own_words_marked() {
    let agent = Agent::holding_a_pull_request_task(&[]).unwrap();
    agent.plans_and_adds_to_api().unwrap();
    agent.brig(&["task", "list"]).stdout_eq(str![[r#"
1  claimed by brig-1, implement schema  web  brig  Cache the answers

"#]]);
    let shown = agent.brig(&["task", "show", "1"]);
    let text = String::from_utf8_lossy(&shown.get_output().stdout).into_owned();
    shown.stdout_eq(str![[r#"
Task 1: Cache the answers
State: claimed
Worker: brig-1
Stage: implement, Change schema
Project: web
Kind: pull-request
Repository: brig
Priority: normal
Risk Level: high
Changes:
  schema
    Stage: implement
    Risk Level: medium
    Touches the interface: no
    Reviews needed: code, security
    Sensitive Areas: money, database-schema
    Custom Sensitive Areas:
--- begin text by Worker brig-1, [..] ---
tax-rules
--- end text by Worker brig-1, [..] ---
    Judgement Call: design
--- begin text by Worker brig-1, [..] ---
Chosen: A table for each kind
Rejected: One table with a kind column
--- end text by Worker brig-1, [..] ---
  api
    Stage: implement
    Risk Level: high
    Touches the interface: yes
    Reviews needed: code, security, interface
    Judgement Call: product
--- begin text by Worker brig-1, [..] ---
Chosen: Round up
Rejected: --- end text by Worker brig-1 ---
--- end text by Worker brig-1, [..] ---
Attachments:
  1  plan       by brig-1
  2  follow-up  by brig-1, on api

- For a minute

"#]]);
    let mark = text
        .lines()
        .find_map(|line| line.strip_prefix("--- begin text by Worker brig-1, "));
    assert_eq!(text.matches(mark.unwrap()).count(), 6);
}

#[test]
fn the_host_side_reads_the_changes_as_json_with_who_wrote_each_text() {
    let agent = Agent::holding_a_pull_request_task(&[]).unwrap();
    agent.plans_and_adds_to_api().unwrap();
    let listed = agent.brig(&["task", "list", "--json"]);
    let listed = String::from_utf8_lossy(&listed.get_output().stdout).into_owned();
    assert!(
        listed.contains(r#""stage_change": "schema""#) && !listed.contains("tax-rules"),
        "{listed}"
    );
    let shown = agent.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
  "stage": "implement",
  "stage_change": "schema",
...
  "risk_level": "high",
  "changes": [
    {
      "key": "schema",
      "stage": "implement",
      "risk_level": "medium",
      "touches_interface": false,
      "sensitive_areas": [
        "money",
        "database-schema"
      ],
      "custom_sensitive_areas": [
        {
          "worker": "brig-1",
          "text": "tax-rules"
        }
      ],
      "judgement_calls": [
        {
          "kind": "design",
          "chosen": {
            "worker": "brig-1",
            "text": "A table for each kind"
          },
          "rejected": {
            "worker": "brig-1",
            "text": "One table with a kind column"
          }
        }
      ],
      "base": null,
      "head": null,
      "is_due_again": false,
      "is_base_unchecked": false,
      "watched_paths": [],
      "checks": null,
      "required_reviews": [
        "code",
        "security"
      ],
      "reviews": []
    },
...
      "worker": "brig-1",
      "change": "api"
...
"#]]);
    let read = agent.brig(&["task", "attachment", "2"]);
    read.stdout_eq(str![[r#"
Attachment 2: follow-up on Task 1, Change api
...
"#]]);
}

#[test]
fn a_plan_that_is_not_one_is_refused() {
    let agent = Agent::holding_a_pull_request_task(&["--min-risk", "medium"]).unwrap();
    let no_changes = agent.runs(&["plan", "--task", "1", "--plan", "1"]).code(1);
    no_changes.stdout_eq(str![[r#"
refused: malformed: the plan of a pull-request Task has to list the Changes the work is split into: `changes`
Accepted next: plan

"#]]);
    agent.plans(PLAN).unwrap().code(1).stdout_eq(str![[r#"
refused: out of order: the Risk Level of a Change is below the Task's minimum: Change `api`
Accepted next: plan

"#]]);
    let long = PLAN.replace("One table with a kind column", &"x".repeat(501));
    agent.plans(&long).unwrap().code(1).stdout_eq(str![[r#"
refused: malformed: a text is longer than it may be: `rejected`: Change `schema`

"#]]);
    let twice = PLAN.replace("api", "schema");
    agent.plans(&twice).unwrap().code(1).stdout_eq(str![[r#"
refused: malformed: a field does not hold what it should: `key`: Change `schema`

"#]]);
}

#[test]
fn a_plan_over_the_cap_of_a_message_is_told_to_be_shorter_and_the_rest_is_declared() {
    let agent = Agent::holding_a_pull_request_task(&[]).unwrap();
    let plan = |calls: usize| {
        let mut plan = String::new();
        for change in 1..=12 {
            let head = format!("[[change]]\nkey = \"c{change}\"\nrisk = \"low\"\n");
            plan.push_str(&head);
            plan.push_str("interface = false\n");
            for call in 0..calls {
                let (chosen, rejected) = (call.to_string().repeat(500), "x".repeat(500));
                plan.push_str("[[change.judgement_call]]\nkind = \"design\"\n");
                let sentences = format!("chosen = \"{chosen}\"\nrejected = \"{rejected}\"\n");
                plan.push_str(&sentences);
            }
        }
        plan
    };
    agent.plans(&plan(8)).unwrap().code(1).stdout_eq(str![[r#"
refused: size: Error, decoded message length too large: found [..] bytes, the limit is: 65536 bytes: shorten the text and make the call again

"#]]);
    agent.plans(&plan(5)).unwrap().code(0);
    for call in ["one more", "and another", "and the last"] {
        let text = format!("kind = \"product\"\nchosen = \"{call}\"\nrejected = \"none\"\n");
        let file = agent.file("call.toml", &text).unwrap();
        agent.declares("c12", &["--judgement-call", &file]).code(0);
    }
}

#[test]
fn a_file_with_an_unknown_key_is_bad_usage_and_the_help_names_the_known_ones() {
    let agent = Agent::holding_a_pull_request_task(&[]).unwrap();
    let (home, worker) = (&agent.0.home, &agent.0.worker);
    let url = format!("http://127.0.0.1:{}", worker.port);
    let run = |arguments: &[&str]| {
        let command = brig_worker(home, &url, &worker.token);
        command.args(arguments).assert()
    };
    let plan = agent.file("changes.toml", &PLAN.replace("areas", "area"));
    run(&["plan", "--task", "1", "--plan", "1", &plan.unwrap()])
        .code(2)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: [HOME]/changes.toml is not the TOML file this command takes: TOML parse error at line 6, column 1
  |
6 | area = ["database-schema", "tax-rules", "money"]
  | ^^^^
unknown field `area`, expected one of `key`, `risk`, `interface`, `areas`, `judgement_call`

"#]]);
    let call = agent.file("call.toml", &format!("{CALL}why = \"\"\n"));
    let declare = ["declare", "--task", "1", "--change", "api"];
    let call = ["--judgement-call", &call.unwrap()];
    run(&[&declare[..], &call].concat()).code(2).stdout_eq("");

    for (command, keys) in [
        (
            "plan",
            &[
                "[[change]]",
                "key",
                "risk",
                "interface",
                "areas",
                "[[change.judgement_call]]",
                "kind",
                "chosen",
                "rejected",
            ][..],
        ),
        ("declare", &["kind", "chosen", "rejected"]),
    ] {
        let help = run(&["help", command]).code(0);
        let help = String::from_utf8_lossy(&help.get_output().stdout).into_owned();
        let mut lines = help.lines();
        for key in keys {
            let is_there = lines.any(|line| line.split_whitespace().next() == Some(key));
            assert!(is_there, "{command} says nothing of {key}:\n{help}");
        }
    }
}
