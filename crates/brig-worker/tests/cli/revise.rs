use std::fs;

use anyhow::Result;
use brig_testkit::{commit, git, head};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::implement::Builder;

const CALL: &str = "kind = \"product\"\nchosen = \"Round up\"\nrejected = \"Round down\"\n";

fn split(keys: &[&str]) -> String {
    let changes = keys
        .iter()
        .map(|key| format!("[[change]]\nkey = \"{key}\"\nrisk = \"low\"\ninterface = false\n"));
    changes.collect()
}

impl Builder {
    fn plans(&self, plan: &str, changes: &str) -> Result<OutputAssert> {
        self.attach("plan")?;
        let file = self.agent.home.path().join("changes.toml");
        fs::write(&file, changes)?;
        let file = file.display().to_string();
        Ok(self.runs(&["plan", "--task", "1", "--plan", plan, &file]))
    }

    fn has_dropped_api() -> Result<Self> {
        let builder = Self::with_a_plan()?;
        builder.uploads()?;
        commit(&builder.agent.clone, &[("schema.rs", "1\n")])?;
        builder.attach("evidence")?;
        let base = ["--base", &builder.start];
        builder.implements("schema", "2", &base).code(0);
        commit(&builder.agent.clone, &[(".envrc", "use flake\n")])?;
        builder.uploads()?;
        builder.attach("evidence")?;
        builder.implements("api", "3", &[]).code(0);
        let call = builder.agent.home.path().join("call.toml");
        fs::write(&call, CALL)?;
        let declare = ["declare", "--task", "1", "--change", "api", "--risk"];
        let more = ["high", "--area", "money", "--area", "tax-rules"];
        let call = ["--judgement-call", &call.display().to_string()];
        builder.runs(&[&declare[..], &more, &call].concat()).code(0);
        let plan = builder.plans("4", &split(&["schema", "web"]))?;
        plan.code(0).stdout_eq(str![[r#"
accepted
Stage: checks, Change schema
Changes:
  schema
  web
Accepted next: implement, checks, verdict, plan

"#]]);
        Ok(builder)
    }
}

#[test]
fn what_a_revised_split_drops_is_shown_apart_on_both_sides() {
    let builder = Builder::has_dropped_api().unwrap();
    builder.runs(&["next"]).code(0).stdout_eq(str![[r#"
accepted
...
Changes:
  schema
    Stage: checks
...
  web
    Stage: implement
    Risk Level: low
    Touches the interface: no
    Reviews needed: code
Dropped Changes, whose causes for the Operator's review stay:
  api
    Risk Level: high
    Sensitive Areas: money
    Custom Sensitive Areas: tax-rules
    Judgement Call: product
      Chosen: Round up
      Rejected: Round down
    A Watched Path matched

- For a minute

"#]]);
    let shown = builder.brig(&["task", "show", "1"]);
    shown.stdout_eq(str![[r#"
...
  web
    Stage: implement
    Risk Level: low
    Touches the interface: no
    Reviews needed: code
Dropped Changes, whose causes for the Operator's review stay:
  api
    Risk Level: high
    Sensitive Areas: money
    Custom Sensitive Areas:
--- begin text by Worker brig-1, [..] ---
tax-rules
--- end text by Worker brig-1, [..] ---
    Judgement Call: product
--- begin text by Worker brig-1, [..] ---
Chosen: Round up
Rejected: Round down
--- end text by Worker brig-1, [..] ---
    Watched Path: .envrc  Scripts that run unasked  1 file
--- begin text by Worker brig-1, [..] ---
.envrc
--- end text by Worker brig-1, [..] ---
Attachments:
  1  plan      by brig-1
  2  evidence  by brig-1
  3  evidence  by brig-1
  4  plan      by brig-1

- For a minute

"#]]);
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
  "dropped_changes": [
    {
      "key": "api",
      "risk_level": "high",
      "touches_interface": false,
      "sensitive_areas": [
        "money"
      ],
...
      "watched_paths": [
        {
          "pattern": ".envrc",
...
"#]]);
}

#[test]
fn a_revised_split_that_takes_a_value_away_or_a_dropped_key_back_is_refused() {
    let builder = Builder::has_dropped_api().unwrap();
    let back = builder.plans("5", &split(&["schema", "api"])).unwrap();
    back.code(1).stdout_eq(str![[r#"
refused: out of order: an earlier plan dropped the Change with that key: give this one another key: Change `api`
Accepted next: implement, checks, verdict, plan

"#]]);
    let declare = ["declare", "--task", "1", "--change", "web", "--interface"];
    builder.runs(&declare).code(0);
    let less = builder.plans("5", &split(&["schema", "web"])).unwrap();
    less.code(1).stdout_eq(str![[r#"
refused: out of order: the plan leaves out what was declared about the Change, and nothing is taken away: `touches_interface`: Change `web`
Accepted next: implement, checks, verdict, plan

"#]]);
    let more = split(&["web"]).replace("false", "true");
    let accepted = builder.plans("5", &more).unwrap();
    accepted.code(0).stdout_eq(str![[r#"
accepted
Stage: implement, Change web
Changes:
  web
Accepted next: implement, plan

"#]]);
}

#[test]
fn a_base_that_holds_a_dropped_change_is_refused_with_the_base_to_give() {
    let builder = Builder::has_dropped_api().unwrap();
    let clone = &builder.agent.clone;
    let top = head(clone).unwrap();
    git(clone, ["checkout", "--quiet", "HEAD~1"]).unwrap();
    let schema = head(clone).unwrap();
    git(clone, ["checkout", "--quiet", &top]).unwrap();
    builder.plans("5", &split(&["web"])).unwrap().code(0);
    builder.uploads().unwrap();
    builder.attach("evidence").unwrap();
    let refused = builder.implements("web", "6", &["--base", &schema]);
    let expected = format!(
        "refused: out of order: the base holds commits that an earlier implement Move gave to a Change: `base`: Change \
         `schema`: the base to give is {}\nAccepted next: implement\n",
        builder.start
    );
    refused.code(1).stdout_eq(expected);
}
