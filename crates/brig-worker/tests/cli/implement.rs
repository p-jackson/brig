use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Result;
use brig_testkit::{Answer, SANDBOX_UPLOAD, SbxStandIn, add_remote_of_sandbox, commit, git, head};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::next::AgentWithAClone;

const PLAN: &str = r#"
[[change]]
key = "schema"
risk = "low"
interface = false

[[change]]
key = "api"
risk = "low"
interface = false
"#;

pub struct Builder {
    pub agent: AgentWithAClone,
    pub stand_in: SbxStandIn,
    pub start: String,
}

impl Builder {
    pub fn with_a_plan() -> Result<Self> {
        let builder = Self::holding_a_task("pull-request")?;
        let changes = builder.agent.home.path().join("changes.toml");
        fs::write(&changes, PLAN)?;
        let changes = changes.display().to_string();
        let plan = ["plan", "--task", "1", "--plan", "1", &changes];
        builder.runs(&plan).code(0);
        Ok(builder)
    }

    pub fn with_a_plan_of_a_report() -> Result<Self> {
        let builder = Self::holding_a_task("report")?;
        let plan = ["plan", "--task", "1", "--plan", "1"];
        builder.runs(&plan).code(0);
        Ok(builder)
    }

    fn holding_a_task(kind: &str) -> Result<Self> {
        let stand_in = SbxStandIn::new()?;
        let agent = AgentWithAClone::under(|home| home.start_coordinator_with(&stand_in))?;
        let builder = Self {
            start: head(&agent.clone)?,
            agent,
            stand_in,
        };
        add_remote_of_sandbox(&builder.checkout(), "brig-brig-1")?;
        let home = &builder.agent.home;
        home.brig(["task", "add", "--project", "web", "--kind", kind])
            .args(["--repo", "brig", "--title", "Cache the answers"])
            .args(["--description", "- For a minute"])
            .assert()
            .code(0);
        builder.agent.next().assert().code(0);
        builder.attach("plan")?;
        Ok(builder)
    }

    pub fn checkout(&self) -> PathBuf {
        self.agent.home.path().join("checkouts/brig")
    }

    pub fn runs(&self, arguments: &[&str]) -> OutputAssert {
        self.agent.runs(arguments).assert().stderr_eq("")
    }

    pub fn attach(&self, label: &str) -> Result<()> {
        let calls = self.stand_in.calls()?.len();
        let file = self.agent.home.path().join("text.md");
        fs::write(&file, format!("- {label} {calls}\n"))?;
        let file = file.display().to_string();
        let attach = ["attach", "--task", "1", "--label", label, &file];
        self.runs(&attach).code(0);
        Ok(())
    }

    pub fn uploads(&self) -> Result<()> {
        let uploads = Answer {
            uploads_from: Some(self.agent.clone.clone()),
            ..Answer::default()
        };
        self.stand_in.expect(SANDBOX_UPLOAD, &uploads)
    }

    pub fn implements(&self, change: &str, evidence: &str, more: &[&str]) -> OutputAssert {
        let implement = ["implement", "--task", "1", "--change", change];
        let implement = [&implement[..], &["--evidence", evidence], more].concat();
        self.runs(&implement)
    }

    pub fn brig(&self, arguments: &[&str]) -> OutputAssert {
        let home = &self.agent.home;
        home.brig(arguments).assert().code(0).stderr_eq("")
    }

    pub fn hidden_refs(&self) -> Result<String> {
        let output = Command::new("git")
            .current_dir(self.checkout())
            .args(["for-each-ref", "--format=%(refname)", "refs/brig"])
            .output()?;
        Ok(String::from_utf8(output.stdout)?)
    }
}

#[test]
fn a_worker_implements_its_changes_and_the_host_side_sees_them() {
    let builder = Builder::with_a_plan().unwrap();
    let clone = &builder.agent.clone;
    let files = [
        (".envrc", "use flake\n"),
        (".github/workflows/ci.yml", "on: push\n"),
    ];
    let schema = commit(clone, &files).unwrap();
    builder.attach("evidence").unwrap();
    let fails = Answer {
        status: 1,
        ..Answer::default()
    };
    builder.stand_in.expect(SANDBOX_UPLOAD, &fails).unwrap();
    builder.uploads().unwrap();
    let start = &builder.start;
    let implemented = builder.implements("schema", "2", &["--base", start]);
    implemented.code(0).stdout_eq(format!(
        "accepted\n\
         Stage: checks, Change schema\n\
         Change schema: {start} to {schema}\n\
         Watched Paths:\n  \
           .github/workflows/**  CI and release pipeline\n    \
             .github/workflows/ci.yml\n  \
           .envrc  Scripts that run unasked\n    \
             .envrc\n\
         Accepted next: implement, checks, verdict, plan\n"
    ));
    let calls = builder.stand_in.calls().unwrap();
    assert_eq!(calls.len(), 2);
    for call in &calls {
        let environment = &call.environment;
        assert!(!environment.contains_key(OsStr::new("SSH_AUTH_SOCK")));
    }

    let api = commit(clone, &[("src/api.rs", "\n")]).unwrap();
    builder.attach("evidence").unwrap();
    builder.uploads().unwrap();
    let more = ["--base", &schema, "--head", &api];
    let implemented = builder.implements("api", "3", &more);
    implemented.code(0).stdout_eq(format!(
        "accepted\n\
         Stage: checks, Change schema\n\
         Change api: {schema} to {api}\n\
         Watched Paths: none matched\n\
         Accepted next: implement, checks, verdict, plan\n"
    ));

    git(clone, ["checkout", "--quiet", &schema]).unwrap();
    let revised = commit(clone, &[(".envrc", "use nix\n")]).unwrap();
    builder.attach("evidence").unwrap();
    builder.uploads().unwrap();
    let implemented = builder.implements("schema", "4", &["--base", &schema]);
    implemented.code(0);
    builder.runs(&["next"]).code(0).stdout_eq(format!(
        "accepted\n...\n\
         Stage: checks, Change schema\n\
         Accepted next: implement, checks, verdict, plan\n\
         Changes:\n  \
           schema\n    \
             Stage: checks\n    \
             Risk Level: low\n    \
             Touches the interface: no\n    \
             Base: {schema}\n    \
             Head: {revised}\n    \
             Reviews needed: code, security\n  \
           api\n    \
             Stage: implement\n    \
             Risk Level: low\n    \
             Touches the interface: no\n    \
             Base: {schema}\n    \
             Head: {api}\n    \
             Due again: what is below it has changed, so it needs another implement Move\n    \
             Reviews needed: code\n\
         ...\n"
    ));

    let listed = builder.brig(&["task", "list"]);
    listed.stdout_eq("1  claimed by brig-1, checks schema  web  brig  Cache the answers\n");
    builder.brig(&["task", "show", "1"]).stdout_eq(str![[r#"
...
Stage: checks, Change schema
...
Changes:
  schema
    Stage: checks
    Risk Level: low
    Touches the interface: no
    Base: [..]
    Head: [..]
    Reviews needed: code, security
    Watched Path: .github/workflows/**  CI and release pipeline  1 file
--- begin text by Worker brig-1, [..] ---
.github/workflows/ci.yml
--- end text by Worker brig-1, [..] ---
    Watched Path: .envrc  Scripts that run unasked  1 file
--- begin text by Worker brig-1, [..] ---
.envrc
--- end text by Worker brig-1, [..] ---
  api
    Stage: implement
    Risk Level: low
    Touches the interface: no
    Base: [..]
    Head: [..]
    Due again: what is below it has changed
    Reviews needed: code
Attachments:
...
"#]]);
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
      "base": "[..]",
      "head": "[..]",
      "is_due_again": false,
      "watched_paths": [
        {
          "pattern": ".github/workflows/**",
          "label": "CI and release pipeline",
          "files": [
            {
              "worker": "brig-1",
              "text": ".github/workflows/ci.yml"
            }
          ],
          "matches": 1
        },
...
      "is_due_again": true,
      "watched_paths": [],
...
"#]]);

    let refs = "refs/brig/1/api\nrefs/brig/1/schema\n";
    assert_eq!(builder.hidden_refs().unwrap(), refs);
    builder.brig(&["task", "cancel", "1"]);
    assert_eq!(builder.hidden_refs().unwrap(), "");
    builder.implements("api", "3", &[]).code(4);
}

#[test]
fn a_hook_that_the_operator_set_for_all_repositories_neither_runs_nor_stops_a_move() {
    let builder = Builder::with_a_plan().unwrap();
    let (home, checkout) = (&builder.agent.home, builder.checkout());
    let (clone, ran) = (&builder.agent.clone, home.path().join("ran"));
    let hook = format!(
        "[hook \"My own.hook\"]\n\tevent = reference-transaction\n\tcommand = \"touch '{}'; exit 1\"\n",
        ran.display()
    );
    fs::write(home.git_settings(), hook).unwrap();
    let fetched = commit(clone, &[("a", "1\n")]).unwrap();
    let held = commit(clone, &[("a", "2\n")]).unwrap();
    let base = ["--base", &builder.start, "--head"];
    for (head, evidence) in [(&fetched, "2"), (&held, "3")] {
        builder.attach("evidence").unwrap();
        builder.uploads().unwrap();
        let more = [&base[..], &[head]].concat();
        builder.implements("schema", evidence, &more).code(0);
        assert_eq!(builder.hidden_refs().unwrap(), "refs/brig/1/schema\n");
        let from = clone.to_str().unwrap();
        git(&checkout, ["fetch", "--quiet", from, &held]).unwrap();
    }
    builder.brig(&["task", "cancel", "1"]);
    assert_eq!(builder.hidden_refs().unwrap(), "");
    assert!(!ran.exists());
}

#[test]
fn an_implement_move_that_is_not_one_is_refused() {
    let builder = Builder::with_a_plan().unwrap();
    builder.attach("evidence").unwrap();
    builder.implements("schema", "2", &[]).code(1).stdout_eq(str![[r#"
refused: out of order: the first Change needs the commit its own diff starts from: `--base` names it: `base`
Accepted next: implement

"#]]);
    let short = ["--base", &builder.start[..8]];
    let refused = builder.implements("schema", "2", &short).code(1);
    refused.stdout_eq(str![[r#"
refused: malformed: a field does not hold what it should: `base`

"#]]);
    builder
        .implements("api", "2", &[])
        .code(1)
        .stdout_eq(str![[r#"
refused: out of order: the Change below has to be implemented first: Change `schema`
Accepted next: implement

"#]]);
    let implement = ["implement", "--task", "1", "--change", "schema"];
    let implement = [&implement[..], &["--evidence", "2"]].concat();
    builder
        .agent
        .runs(&implement)
        .env_remove("WORKSPACE_DIR")
        .assert()
        .code(1)
        .stderr_eq("error: WORKSPACE_DIR does not say where the clone is\n");
}
