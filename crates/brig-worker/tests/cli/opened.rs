use std::fs;

use anyhow::Result;
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::implement::Builder;
use crate::verdict::verdict_to_open;

impl Builder {
    pub fn opens(&self, text: &str) -> Result<OutputAssert> {
        let file = self.agent.home.path().join("opened.toml");
        fs::write(&file, text)?;
        let file = file.display().to_string();
        Ok(self.agent.runs(&["opened", "--task", "1", &file]).assert())
    }
}

pub fn pull_request(change: &str, number: u32, head: &str) -> String {
    format!(
        "[[change]]\nkey = \"{change}\"\nurl = \"https://github.com/p-jackson/brig/pull/{number}\"\n\
         branch = \"eng-1/{change}\"\nhead = \"{head}\"\n"
    )
}

fn has_opened() -> Result<(Builder, [String; 2])> {
    let (builder, commits) = Builder::has_both_changes_through()?;
    builder.recommends(&verdict_to_open(&commits))?.code(0);
    let [schema, api] = &commits;
    let text = pull_request("api", 8, api) + &pull_request("schema", 7, schema);
    builder.brig(&[
        "task",
        "add",
        "--project",
        "web",
        "--kind",
        "pull-request",
        "--repo",
        "brig",
        "--title",
        "Show the answers",
        "--description",
        "- In a list",
        "--depends-on",
        "1",
    ]);
    for _ in 0..2 {
        let accepted = builder.opens(&text)?;
        accepted.code(0).stderr_eq("").stdout_eq(str![[r#"
accepted
Task 1 is complete: `brig-worker next` asks for another

"#]]);
    }
    Ok((builder, commits))
}

#[test]
fn the_pull_requests_of_a_task_complete_it_and_are_handed_to_the_worker_of_the_next() {
    let (builder, [schema, api]) = has_opened().unwrap();
    assert_eq!(builder.hidden_refs().unwrap(), "");
    let listed = builder.brig(&["task", "list"]);
    listed.stdout_eq(str![[r#"
1  complete  web  brig  Cache the answers
2  ready     web  brig  Show the answers

"#]]);
    let opened = |of: &str| {
        format!(
            "Pull requests{of}:\n  \
               schema  https://github.com/p-jackson/brig/pull/7  at {schema}\n  \
               api  https://github.com/p-jackson/brig/pull/8  at {api}\n\
             Their branches:\n\
             --- begin text by Worker brig-1, [..] ---\n\
             schema: eng-1/schema\n\
             api: eng-1/api\n\
             --- end text by Worker brig-1, [..] ---\n"
        )
    };
    let next = builder.runs(&["next"]).code(0);
    next.stdout_eq(format!(
        "accepted\n\
         Newly claimed: [..]\n\
         Task 2: Show the answers\n\
         Kind: pull-request\n\
         Repository: brig\n\
         Priority: normal\n\
         Stage: plan\n\
         Accepted next: plan\n\
         Depends on:\n  \
           1  complete  Cache the answers\n\
         {}\n\
         - In a list\n",
        opened(" of Task 1")
    ));
    let read = builder.runs(&["task", "1"]).code(0);
    read.stdout_eq(format!(
        "accepted\n\
         Held by this Worker: no\n\
         Task 1: Cache the answers\n\
         Kind: pull-request\n\
         Repository: brig\n\
         Priority: normal\n\
         State: complete\n\
         {}\
         Attachments:\n\
         ...\n\
         - For a minute\n",
        opened("")
    ));
    let listed = builder.runs(&["tasks"]).code(0);
    listed.stdout_eq(format!(
        "accepted\n\
         ID  STATE     HELD BY  KIND [..]\n\
         1   complete  -        pull-request [..]\n\
         2   claimed   brig-1   pull-request [..]\n\
         {}",
        opened(" of Task 1")
    ));
}

#[test]
fn the_host_side_sees_the_pull_requests_and_only_the_task_itself_names_their_branches() {
    let (builder, [schema, api]) = has_opened().unwrap();
    let shown = builder.brig(&["task", "show", "1"]);
    shown.stdout_eq(format!(
        "Task 1: Cache the answers\n\
         State: complete\n\
         ...\n\
         Pull requests:\n  \
           schema\n    \
             URL: https://github.com/p-jackson/brig/pull/7\n    \
             Head: {schema}\n    \
             Branch:\n\
         --- begin text by Worker brig-1, [..] ---\n\
         eng-1/schema\n\
         --- end text by Worker brig-1, [..] ---\n  \
           api\n    \
             URL: https://github.com/p-jackson/brig/pull/8\n    \
             Head: {api}\n    \
             Branch:\n\
         --- begin text by Worker brig-1, [..] ---\n\
         eng-1/api\n\
         --- end text by Worker brig-1, [..] ---\n\
         Attachments:\n\
         ...\n"
    ));
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
  "pull_requests": [
    {
      "change": "schema",
      "url": "https://github.com/p-jackson/brig/pull/7",
      "branch": {
        "worker": "brig-1",
        "text": "eng-1/schema"
      },
      "head": "[..]"
    },
    {
      "change": "api",
      "url": "https://github.com/p-jackson/brig/pull/8",
      "branch": {
        "worker": "brig-1",
        "text": "eng-1/api"
      },
      "head": "[..]"
    }
  ],
...
"#]]);
    for more in [&[][..], &["--json"]] {
        let listed = builder.brig(&[&["task", "list"], more].concat());
        let listed = String::from_utf8_lossy(&listed.get_output().stdout).into_owned();
        assert!(!listed.contains("eng-1"), "{listed}");
    }
}

#[test]
fn a_pull_request_that_is_not_what_the_verdict_allowed_is_refused_by_its_change() {
    let (builder, commits) = Builder::has_both_changes_through().unwrap();
    let [schema, api] = &commits;
    let both = pull_request("schema", 7, schema) + &pull_request("api", 8, api);
    let early = builder.opens(&both).unwrap();
    early.code(1).stdout_eq(str![[r#"
refused: out of order: the Stage of the Task does not accept this Move
Accepted next: implement, checks, self-review, verdict, plan

"#]]);
    let accepted = builder.recommends(&verdict_to_open(&commits)).unwrap();
    accepted.code(0);
    let next = "Accepted next: opened, implement, plan\n";
    for (text, expected) in [
        (
            pull_request("schema", 7, schema),
            format!(
                "refused: out of order: every Change the Verdict named needs its pull request: \
                 `changes`: Change `api`\n{next}"
            ),
        ),
        (
            both.replace(api, schema),
            format!(
                "refused: out of order: the pull request has to end at the commit the Verdict \
                 named for the Change: `head`: Change `api`\n{next}"
            ),
        ),
        (
            both.replace("p-jackson/brig/pull/8", "grace/brig/pull/8"),
            format!(
                "refused: out of order: the pull request is not in the Repository of the Task on \
                 github.com: `url`: Change `api`\n{next}"
            ),
        ),
        (
            both.replace("pull/8", "pull/8/files"),
            "refused: malformed: a field does not hold what it should: `url`: Change `api`\n"
                .into(),
        ),
        (
            both.replace("eng-1/api", "refs/heads/eng-1/api"),
            "refused: malformed: a branch is named without `refs/heads/`: leave it out: `branch`: \
             Change `api`\n"
                .into(),
        ),
        (
            both.replace("eng-1/api", "eng-1 api"),
            "refused: malformed: a field does not hold what it should: `branch`: Change `api`\n"
                .into(),
        ),
    ] {
        let refused = builder.opens(&text).unwrap();
        refused.code(1).stderr_eq("").stdout_eq(expected);
    }
    builder.opens(&both).unwrap().code(0);
}

#[test]
fn an_unknown_key_is_bad_usage_and_the_help_names_the_known_ones() {
    let builder = Builder::with_a_plan().unwrap();
    let text = pull_request("schema", 7, "a") + "title = \"One\"\n";
    let refused = builder.opens(&text).unwrap().code(2).stdout_eq("");
    let said = String::from_utf8_lossy(&refused.get_output().stderr).into_owned();
    assert!(said.contains("unknown field `title`"), "{said}");
    let help = builder.runs(&["help", "opened"]).code(0);
    let help = String::from_utf8_lossy(&help.get_output().stdout).into_owned();
    for key in ["[[change]]", "key", "url", "branch", "head"] {
        let mut lines = help.lines();
        let is_there = lines.any(|line| line.split_whitespace().next() == Some(key));
        assert!(is_there, "{key}:\n{help}");
    }
}
