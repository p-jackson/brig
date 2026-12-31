use std::fs;

use anyhow::Result;
use brig_testkit::commit;
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::implement::Builder;

impl Builder {
    pub fn checks(
        &self,
        change: &str,
        result: &str,
        attachment: &str,
        more: &[&str],
    ) -> OutputAssert {
        let checks = ["checks", "--task", "1", "--change", change];
        let values = ["--result", result, "--checks", attachment];
        self.runs(&[&checks[..], &values, more].concat())
    }

    pub fn reviews(&self, change: &str, text: &str) -> Result<OutputAssert> {
        let file = self.agent.home.path().join("reviews.toml");
        fs::write(&file, text)?;
        let file = file.display().to_string();
        Ok(self.runs(&["self-review", "--task", "1", "--change", change, &file]))
    }

    pub fn has_built_schema() -> Result<Self> {
        let builder = Self::with_a_plan()?;
        commit(&builder.agent.clone, &[("schema.sql", "1\n")])?;
        builder.attach("evidence")?;
        builder.uploads()?;
        let start = builder.start.clone();
        builder
            .implements("schema", "2", &["--base", &start])
            .code(0);
        Ok(builder)
    }

    pub fn attaches(&self, label: &str, text: &str) -> Result<()> {
        let file = self.agent.home.path().join("own.md");
        fs::write(&file, text)?;
        let file = file.display().to_string();
        self.runs(&["attach", "--task", "1", "--label", label, &file])
            .code(0);
        Ok(())
    }
}

#[test]
fn a_worker_checks_and_reviews_a_change_round_by_round_and_the_host_side_sees_it() {
    let builder = Builder::has_built_schema().unwrap();
    builder.attaches("checks", "- One failed\n").unwrap();
    for _ in 0..2 {
        let failed = builder.checks("schema", "fail", "3", &[]);
        failed.code(0).stdout_eq(str![[r#"
accepted
Stage: checks, Change schema, round 1
Round: 1 of Change schema
Accepted next: implement, checks, verdict, plan

"#]]);
    }
    let review = "[[review]]\nreviewer = \"code\"\nresult = \"changes\"\nattachment = 4\n";
    builder.attaches("self-review", "- One finding\n").unwrap();
    let early = builder.reviews("schema", review).unwrap();
    early.code(1).stdout_eq(str![[r#"
refused: out of order: the checks of the Change have to pass on its head first, or to be none: Change `schema`
Accepted next: implement, checks

"#]]);
    builder.attaches("checks", "- All passed\n").unwrap();
    builder.checks("schema", "pass", "5", &[]).code(0);
    let reviewed = builder.reviews("schema", review).unwrap();
    reviewed.code(0).stdout_eq(str![[r#"
accepted
Stage: self-review, Change schema, round 2
Accepted next: implement, checks, self-review, verdict, plan

"#]]);
    let listed = builder.brig(&["task", "list"]);
    listed.stdout_eq(
        "1  claimed by brig-1, self-review schema round 2  web  brig  Cache the answers\n",
    );

    builder.attaches("self-review", "- None now\n").unwrap();
    let review = review.replace("changes", "pass").replace('4', "6");
    let reviewed = builder.reviews("schema", &review).unwrap();
    reviewed.code(0).stdout_eq(str![[r#"
accepted
Stage: implement, Change api
Accepted next: implement, checks, self-review, plan

"#]]);
}

#[test]
fn a_self_review_that_is_due_again_says_so_to_the_worker_and_the_host_side() {
    let builder = Builder::has_built_schema().unwrap();
    builder.attaches("checks", "- All passed\n").unwrap();
    builder.checks("schema", "pass", "3", &[]).code(0);
    builder.attaches("self-review", "- None\n").unwrap();
    let review = "[[review]]\nreviewer = \"code\"\nresult = \"pass\"\nattachment = 4\n";
    builder.reviews("schema", review).unwrap().code(0);
    let raise = ["declare", "--task", "1", "--change", "schema"];
    let raise = [&raise[..], &["--risk", "medium"]].concat();
    builder.runs(&raise).code(0).stdout_eq(str![[r#"
accepted
Changes:
  schema
    Stage: self-review
    Risk Level: medium
    Touches the interface: no
    Base: [..]
    Head: [..]
    Checks: pass, round 1
    Reviews needed: code, security
    Review of code: pass, round 1, out of date

"#]]);
    builder.attaches("self-review", "- Again\n").unwrap();
    let missing = builder
        .reviews("schema", &review.replace('4', "5"))
        .unwrap();
    missing.code(1).stdout_eq(str![[r#"
refused: out of order: the Change needs the result of another review too: `security`: Change `schema`
Accepted next: implement, checks, self-review

"#]]);
    builder.brig(&["task", "show", "1"]).stdout_eq(str![[r#"
...
Stage: self-review, Change schema, round 1
...
  schema
    Stage: self-review
    Risk Level: medium
    Touches the interface: no
    Base: [..]
    Head: [..]
    Checks: pass, round 1
    Reviews needed: code, security
    Review of code: pass, round 1, out of date
  api
    Stage: implement
...
"#]]);
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
  "stage": "self-review",
  "stage_change": "schema",
  "stage_round": 1,
...
      "stage": "self-review",
...
      "checks": {
        "result": "pass",
        "round": 1,
        "is_current": true
      },
      "required_reviews": [
        "code",
        "security"
      ],
      "reviews": [
        {
          "reviewer": "code",
          "result": "pass",
          "round": 1,
          "is_current": false
        }
      ]
...
"#]]);
}

#[test]
fn checks_that_are_not_of_the_recorded_head_are_refused() {
    let builder = Builder::has_built_schema().unwrap();
    let clone = &builder.agent.clone;
    let later = commit(clone, &[("schema.sql", "2\n")]).unwrap();
    builder.attaches("checks", "- All passed\n").unwrap();
    let refused = str![[r#"
refused: out of order: the commit is not the one the last implement Move on the Change named as its head: `commit`: Change `schema`
Accepted next: implement, checks

"#]];
    for more in [&[][..], &["--commit", &later]] {
        let checked = builder.checks("schema", "pass", "3", more);
        checked.code(1).stdout_eq(refused.clone());
    }
    let short = builder.checks("schema", "pass", "3", &["--commit", &later[..8]]);
    short.code(1).stdout_eq(str![[r#"
refused: malformed: a field does not hold what it should: `commit`

"#]]);
}

#[test]
fn a_change_with_no_checks_that_is_all_reviewed_is_through() {
    let builder = Builder::has_built_schema().unwrap();
    builder.attaches("checks", "- There are none\n").unwrap();
    builder.checks("schema", "none", "3", &[]).code(0);
    builder.attaches("self-review", "- None\n").unwrap();
    let review = "[[review]]\nreviewer = \"code\"\nresult = \"pass\"\nattachment = 4\n";
    builder.reviews("schema", review).unwrap().code(0);
    builder.runs(&["next"]).code(0).stdout_eq(str![[r#"
...
  schema
    Stage: none left, the Change is through
...
    Checks: none-found, round 1
    Reviews needed: code
    Review of code: pass, round 1
...
"#]]);
}

#[test]
fn a_later_round_may_have_the_same_text() {
    let builder = Builder::has_built_schema().unwrap();
    for round in ["1", "2"] {
        builder.attaches("checks", "- One failed\n").unwrap();
        let id = if round == "1" { "3" } else { "4" };
        let failed = builder.checks("schema", "fail", id, &[]).code(0);
        let said = String::from_utf8_lossy(&failed.get_output().stdout).into_owned();
        assert!(said.contains(&format!("Round: {round} of")), "{said}");
    }
    let used = builder.checks("schema", "pass", "4", &[]).code(1);
    used.stdout_eq(str![[r#"
refused: out of order: an earlier Move named the Attachment already: attach the text again
Accepted next: implement, checks

"#]]);
}

#[test]
fn a_file_of_reviews_with_an_unknown_key_is_bad_usage_and_the_help_names_the_known_ones() {
    let builder = Builder::with_a_plan().unwrap();
    let file = builder.agent.home.path().join("reviews.toml");
    let text = "[[review]]\nreviewer = \"code\"\nresult = \"pass\"\nattachment = 1\nround = 1\n";
    fs::write(&file, text).unwrap();
    let file = file.display().to_string();
    let review = ["self-review", "--task", "1", "--change", "schema", &file];
    let refused = builder.agent.runs(&review).assert().code(2);
    refused.stdout_eq("").stderr_eq(str![[r#"
...
unknown field `round`, expected one of `reviewer`, `result`, `attachment`

"#]]);
    let code = "[[review]]\nreviewer = \"code\"\nresult = \"could-not-run\"\nattachment = 1\n";
    let refused = builder.reviews("schema", code).unwrap();
    refused.code(1).stdout_eq(str![[r#"
refused: malformed: a field does not hold what it should: `result`

"#]]);
    let help = builder.runs(&["help", "self-review"]).code(0);
    let help = String::from_utf8_lossy(&help.get_output().stdout).into_owned();
    for key in ["[[review]]", "reviewer", "result", "attachment"] {
        let mut lines = help.lines();
        let is_there = lines.any(|line| line.split_whitespace().next() == Some(key));
        assert!(is_there, "{key}:\n{help}");
    }
}
