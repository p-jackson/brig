use std::fs;

use anyhow::Result;
use brig_testkit::{commit, head};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::alerts::sent_in_the_end;
use crate::implement::Builder;

const PASSED: &str = "[[review]]\nreviewer = \"code\"\nresult = \"pass\"\nattachment = ";

impl Builder {
    pub fn recommends(&self, text: &str) -> Result<OutputAssert> {
        let file = self.agent.home.path().join("verdict.toml");
        fs::write(&file, text)?;
        let file = file.display().to_string();
        Ok(self.runs(&["verdict", "--task", "1", &file]))
    }

    fn gets_schema_through(&self) -> Result<String> {
        self.attaches("checks", "- All passed\n")?;
        self.checks("schema", "pass", "3", &[]).code(0);
        self.attaches("self-review", "- None\n")?;
        self.reviews("schema", &format!("{PASSED}4\n"))?.code(0);
        head(&self.agent.clone)
    }

    pub fn has_both_changes_through() -> Result<(Self, [String; 2])> {
        Self::has_built_schema()?.gets_both_through()
    }

    fn gets_both_through(self) -> Result<(Self, [String; 2])> {
        let builder = self;
        let schema = builder.gets_schema_through()?;
        let api = commit(&builder.agent.clone, &[("api.rs", "1\n")])?;
        builder.attach("evidence")?;
        builder.uploads()?;
        builder.implements("api", "5", &[]).code(0);
        builder.attaches("checks", "- All passed too\n")?;
        builder.checks("api", "pass", "6", &[]).code(0);
        builder.attaches("self-review", "- None too\n")?;
        let reviewed = builder.reviews("api", &format!("{PASSED}7\n"))?;
        reviewed.code(0).stdout_eq(str![[r#"
accepted
Stage: verdict
Accepted next: implement, checks, self-review, verdict, plan

"#]]);
        builder.attaches("verdict-reasons", "- All is met\n")?;
        Ok((builder, [schema, api]))
    }

    pub fn has_high_risk_and_no_checks_on_api() -> Result<(Self, [String; 2])> {
        let builder = Self::has_built_schema()?;
        let schema = builder.gets_schema_through()?;
        let api = commit(&builder.agent.clone, &[("api.rs", "1\n")])?;
        builder.attach("evidence")?;
        builder.uploads()?;
        builder.implements("api", "5", &[]).code(0);
        let raise = ["declare", "--task", "1", "--change", "api", "--risk"];
        builder.runs(&[&raise[..], &["high"]].concat()).code(0);
        builder.attaches("verdict-reasons", "- One test fails\n")?;
        Ok((builder, [schema, api]))
    }
}

pub fn verdict_to_open([schema, api]: &[String; 2]) -> String {
    format!(
        "recommendation = \"open\"\nreasons = 8\n\
         [[change]]\nkey = \"schema\"\ncommit = \"{schema}\"\nread = false\n\
         [[change]]\nkey = \"api\"\ncommit = \"{api}\"\nread = false\n"
    )
}

pub fn verdict_on([schema, api]: &[String; 2], recommendation: &str) -> String {
    format!(
        "recommendation = \"{recommendation}\"\nreasons = 6\n\n\
         [[change]]\nkey = \"schema\"\ncommit = \"{schema}\"\nread = false\n\n\
         [[change]]\nkey = \"api\"\ncommit = \"{api}\"\nread = true\n\
         files = [\"api.rs\"]\ncauses = [\"rounds-exhausted\"]\n"
    )
}

#[test]
fn a_verdict_that_asks_for_a_review_waits_for_it_on_both_sides() {
    let (builder, commits) = Builder::has_high_risk_and_no_checks_on_api().unwrap();
    let refused = builder.recommends(&verdict_on(&commits, "open")).unwrap();
    refused.code(1).stdout_eq(str![[r#"
refused: out of order: the Verdict cannot be to open while there is a cause for the Operator's review
Causes:
  api: high-risk, said by this Worker
  api: rounds-exhausted, said by this Worker
  api: not-through, found by the Coordinator
Accepted next: implement, checks, self-review, verdict, plan

"#]]);
    for _ in 0..2 {
        let accepted = builder
            .recommends(&verdict_on(&commits, "review-first"))
            .unwrap();
        accepted.code(0).stdout_eq(str![[r#"
accepted
Waiting for the Operator's review: `brig-worker wait --task 1` until it ends

"#]]);
    }
    let told = [
        "Brig: review needed",
        "brig-1 · Cache the answers · a high Risk Level, rounds exhausted, a Change is not through",
    ];
    sent_in_the_end(&builder.agent.home, &[told]).unwrap();
    builder.runs(&["next"]).code(0).stdout_eq(str![[r#"
accepted
Resumed: this Worker held the Task already
Task 1: Cache the answers
...
Waiting for the Operator's review: `brig-worker wait --task 1` until it ends
Changes:
...
"#]]);
    let wait = ["wait", "--task", "1", "--hold", "1"];
    builder.runs(&wait).code(0).stdout_eq(str![[r#"
accepted
Nothing yet: Task 1 is still waiting
...
"#]]);

    let row = "1  waiting-for-review, held by brig-1  web  brig  Cache the answers\n";
    for more in [&[][..], &["--state", "waiting-for-review"]] {
        let listed = builder.brig(&[&["task", "list"], more].concat());
        listed.stdout_eq(row);
    }
    let claimed = builder.brig(&["task", "list", "--state", "claimed"]);
    claimed.stdout_eq("");
}

#[test]
fn a_base_that_could_not_be_checked_is_a_cause_on_both_sides() {
    let builder = Builder::with_a_plan().unwrap();
    let clone = &builder.agent.clone;
    let base = commit(clone, &[("newer.rs", "1\n")]).unwrap();
    commit(clone, &[("schema.rs", "1\n")]).unwrap();
    builder.uploads().unwrap();
    builder.attach("evidence").unwrap();
    let implemented = builder.implements("schema", "2", &["--base", &base]);
    implemented.code(0);
    let (builder, commits) = builder.gets_both_through().unwrap();
    let to_open = verdict_to_open(&commits);
    let refused = builder.recommends(&to_open).unwrap();
    refused.code(1).stdout_eq(str![[r#"
refused: out of order: the Verdict cannot be to open while there is a cause for the Operator's review
Causes:
  schema: base-not-checked, found by the Coordinator
Accepted next: implement, checks, self-review, verdict, plan

"#]]);
    let review_first = to_open.replace("\"open\"", "\"review-first\"");
    builder.recommends(&review_first).unwrap().code(0);
    let shown = builder.brig(&["task", "show", "1"]);
    let head = &commits[0];
    shown.stdout_eq(format!(
        "...\n    \
             Base: {base}\n    \
             Head: {head}\n    \
             Base not checked: a pull request may bring in commits below it that no diff here \
         shows\n\
         ...\n  \
           Cause: base-not-checked, Change schema, found by the Coordinator\n\
         ...\n"
    ));
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
      "is_base_unchecked": true,
...
        "cause": "base-not-checked",
        "is_found_by_coordinator": true
...
"#]]);
    let told = [
        "Brig: review needed",
        "brig-1 · Cache the answers · a base could not be checked",
    ];
    sent_in_the_end(&builder.agent.home, &[told]).unwrap();
}

#[test]
fn a_verdict_is_shown_with_its_causes_its_commits_and_its_reasons() {
    let (builder, commits) = Builder::has_high_risk_and_no_checks_on_api().unwrap();
    let accepted = builder.recommends(&verdict_on(&commits, "review-first"));
    accepted.unwrap().code(0);
    let [schema, api] = commits;
    let shown = builder.brig(&["task", "show", "1"]);
    shown.stdout_eq(format!(
        "Task 1: Cache the answers\n\
         State: waiting-for-review\n\
         Worker: brig-1\n\
         Project: web\n\
         ...\n\
         Verdict 6: review-first, by brig-1\n  \
           Cause: high-risk, Change api, said by the Worker\n  \
           Cause: rounds-exhausted, Change api, said by the Worker\n  \
           Cause: not-through, Change api, found by the Coordinator\n  \
           schema\n    \
             Commit: {schema}\n    \
             To read: no\n  \
           api\n    \
             Commit: {api}\n    \
             To read: yes, these files\n\
         [..]brig-1[..]\n\
         api.rs\n\
         [..]brig-1[..]\n  \
           Reasons: Attachment 6\n\
         [..]brig-1[..]\n\
         - One test fails\n\
         [..]brig-1[..]\n\
         ...\n"
    ));
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
  "state": "waiting-for-review",
  "cancelled_dependencies": [],
  "holder": "brig-1",
  "is_holder_silent": false,
...
  "verdict": {
    "id": 6,
    "worker": "brig-1",
    "recommendation": "review-first",
    "causes": [
      {
        "change": "api",
        "cause": "high-risk",
        "is_found_by_coordinator": false
      },
      {
        "change": "api",
        "cause": "rounds-exhausted",
        "is_found_by_coordinator": false
      },
      {
        "change": "api",
        "cause": "not-through",
        "is_found_by_coordinator": true
      }
    ],
    "changes": [
      {
        "change": "schema",
        "commit": "[..]",
        "should_be_read": false,
        "files": []
      },
      {
        "change": "api",
        "commit": "[..]",
        "should_be_read": true,
        "files": [
          {
            "worker": "brig-1",
            "text": "api.rs"
          }
        ]
      }
    ],
    "reasons_attachment_id": 6,
    "reasons": {
      "worker": "brig-1",
      "text": "- One test fails/n"
    }
  },
...
"#]]);
}

#[test]
fn a_verdict_to_open_leads_to_the_open_stage() {
    let (builder, commits) = Builder::has_both_changes_through().unwrap();
    let text = verdict_to_open(&commits);
    let needless = text.replace("open", "review-first");
    let refused = builder.recommends(&needless).unwrap();
    refused.code(1).stdout_eq(str![[r#"
refused: out of order: there is no cause for the Operator's review: recommend to open, or say you are stuck when a doubt fits no cause
Accepted next: implement, checks, self-review, verdict, plan

"#]]);
    let accepted = builder.recommends(&text).unwrap();
    accepted.code(0).stdout_eq(str![[r#"
accepted
Stage: open
Accepted next: opened, implement, plan

"#]]);
    let listed = builder.brig(&["task", "list"]);
    listed.stdout_eq("1  claimed by brig-1, open  web  brig  Cache the answers\n");
    let raise = ["declare", "--task", "1", "--change", "api", "--interface"];
    builder.runs(&raise).code(1).stdout_eq(str![[r#"
refused: out of order: the Verdict on the Task is accepted, and it covers the Changes as they are

"#]]);
}

#[test]
fn a_verdict_with_an_unknown_key_or_cause_is_bad_usage_and_the_help_names_the_known_ones() {
    let builder = Builder::with_a_plan().unwrap();
    let file = builder.agent.home.path().join("verdict.toml");
    let text =
        "recommendation = \"open\"\nreasons = 1\n[[change]]\nkey = \"schema\"\nread = true\n";
    for (more, expected) in [
        ("why = 1\n", "unknown field `why`"),
        (
            "causes = [\"high-risk\"]\n",
            "unknown variant `high-risk`, expected one of `criterion-not-met`, `finding-open`, \
             `rounds-exhausted`",
        ),
    ] {
        fs::write(&file, format!("{text}{more}")).unwrap();
        let file = file.display().to_string();
        let refused = builder.agent.runs(&["verdict", "--task", "1", &file]);
        let refused = refused.assert().code(2).stdout_eq("");
        let said = String::from_utf8_lossy(&refused.get_output().stderr).into_owned();
        assert!(said.contains(expected), "{said}");
    }
    let help = builder.runs(&["help", "verdict"]).code(0);
    let help = String::from_utf8_lossy(&help.get_output().stdout).into_owned();
    for key in [
        "recommendation",
        "reasons",
        "[[change]]",
        "key",
        "commit",
        "read",
        "files",
        "causes",
        "criterion-not-met",
        "finding-open",
        "rounds-exhausted",
    ] {
        let mut lines = help.lines();
        let is_there = lines.any(|line| line.split_whitespace().next() == Some(key));
        assert!(is_there, "{key}:\n{help}");
    }
}
