use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use brig_testkit::commit;
use snapbox::str;

use crate::implement::Builder;

impl Builder {
    fn builds_both() -> Result<(Self, [String; 2])> {
        let builder = Self::with_a_plan()?;
        let clone = &builder.agent.clone;
        let schema = commit(clone, &[("schema.sql", "1\n")])?;
        builder.attach("evidence")?;
        builder.uploads()?;
        let more = ["--base", &builder.start];
        builder.implements("schema", "2", &more).code(0);
        let api = commit(clone, &[("api.rs", "1\n")])?;
        builder.attach("evidence")?;
        builder.uploads()?;
        builder.implements("api", "3", &[]).code(0);
        Ok((builder, [schema, api]))
    }

    fn worktree(&self) -> PathBuf {
        self.agent.home.path().join("data/review/1")
    }
}

#[test]
fn a_task_is_laid_out_for_the_operator_and_goes_when_it_ends() {
    let builder = Builder::with_a_plan().unwrap();
    let home = &builder.agent.home;
    let refused = home.brig(["review", "1"]).assert().code(1);
    refused.stdout_eq("").stderr_eq(str![[r#"
error: the Coordinator refused: Task 1 has no implemented Change, so there is nothing to review

"#]]);

    let (builder, [schema, api]) = Builder::builds_both().unwrap();
    let (home, start) = (&builder.agent.home, &builder.start);
    builder.brig(&["review", "1"]).stdout_eq(format!(
        "[HOME]/data/review/1\n\
         schema  git diff {start}..{schema}\n\
         api     git diff {schema}..{api}\n"
    ));
    assert!(builder.worktree().join("api.rs").exists());
    builder.brig(&["repo", "check", "brig"]);
    builder.brig(&["leftover", "list"]).stdout_eq("");
    builder.brig(&["task", "cancel", "1"]);
    assert!(!builder.worktree().exists());
    assert_eq!(builder.hidden_refs().unwrap(), "");
    let refused = home.brig(["review", "1"]).assert().code(1);
    refused.stdout_eq("").stderr_eq(str![[r#"
error: the Coordinator refused: Task 1 is cancelled, so its commits are no longer kept for review

"#]]);
}

#[test]
fn an_edited_worktree_is_a_leftover_until_the_operator_deletes_it() {
    let (builder, [_, api]) = Builder::builds_both().unwrap();
    let home = &builder.agent.home;
    builder.brig(&["review", "1"]);
    let file = builder.worktree().join("api.rs");
    fs::write(&file, "Mine\n").unwrap();
    let opened = home.brig(["review", "1"]).assert().code(0);
    opened.stderr_eq(str![[r#"
warning: the worktree has changes of yours, so it was left as it is

"#]]);

    let newest = commit(&builder.agent.clone, &[("api.rs", "2\n")]).unwrap();
    builder.attach("evidence").unwrap();
    builder.uploads().unwrap();
    builder.implements("api", "4", &[]).code(0);
    let opened = home.brig(["review", "1"]).assert().code(0);
    opened.stderr_eq(format!(
        "warning: the worktree has changes of yours, so it was left at {api}, which is not the \
         newest: undo them or delete the directory, then run this again\n"
    ));
    let opened = builder.brig(&["review", "1", "--json"]);
    opened.stdout_eq(format!(
        r#"{{
  "path": "[HOME]/data/review/1",
  "commit": "{api}",
  "is_edited": true,
  "changes": [
    {{
      "key": "schema",
      "base": "[..]",
      "head": "[..]"
    }},
    {{
      "key": "api",
      "base": "[..]",
      "head": "{newest}"
    }}
  ]
}}
"#
    ));

    builder.brig(&["task", "release", "1"]);
    assert_eq!(fs::read_to_string(&file).unwrap(), "Mine\n");
    builder.brig(&["leftover", "list"]).stdout_eq(str![[r#"
1  of Task 1  kept [..]  [HOME]/data/review/1

"#]]);
    let listed = builder.brig(&["leftover", "list", "--json"]);
    listed.stdout_eq(str![[r#"
{
  "leftovers": [
    {
      "id": 1,
      "task_id": 1,
      "path": "[HOME]/data/review/1",
      "kept_at_ms": [..]
    }
  ]
}

"#]]);
    builder.brig(&["leftover", "delete", "1"]).stdout_eq("");
    assert!(!builder.worktree().exists());
    builder.brig(&["leftover", "list"]).stdout_eq("");
    let refused = home.brig(["leftover", "delete", "1"]).assert().code(1);
    refused.stderr_eq(str![[r#"
error: the Coordinator refused: there is no Leftover 1

"#]]);
}
