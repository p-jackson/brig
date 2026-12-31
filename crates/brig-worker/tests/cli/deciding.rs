use anyhow::Result;
use brig_testkit::commit;
use snapbox::str;

use crate::implement::Builder;
use crate::verdict::verdict_on;

impl Builder {
    fn waits_for_review() -> Result<(Self, [String; 2])> {
        let (builder, commits) = Self::has_high_risk_and_no_checks_on_api()?;
        let accepted = builder.recommends(&verdict_on(&commits, "review-first"));
        accepted?.code(0);
        Ok((builder, commits))
    }
}

#[test]
fn a_task_is_sent_back_and_its_worker_is_told_what_to_revise() {
    let (builder, commits) = Builder::waits_for_review().unwrap();
    let send_back = ["task", "send-back", "1", "--message", "- Name the cache"];
    builder.brig(&send_back).stdout_eq(str![[r#"
Sent back: Verdict 6, by brig-1
Attachment: 7
No Session was listening: one is told when it next waits or asks for work. When none is open, `brig worker open brig-1` starts one

"#]]);
    let again = builder.agent.home.brig(send_back).assert().code(1);
    again.stdout_eq("").stderr_eq(str![[r#"
error: the Coordinator refused: Task 1 is claimed, and only a Task that waits for review can be sent back or rejected

"#]]);

    let repeated = builder.recommends(&verdict_on(&commits, "review-first"));
    repeated.unwrap().code(1).stdout_eq(str![[r#"
refused: out of order: the Operator answered the last Verdict by sending the Task back, so read the feedback before the next Move: `brig-worker attachment 7` prints it
Accepted next: implement, plan

"#]]);

    let wait = ["wait", "--task", "1", "--hold", "1"];
    builder.runs(&wait).code(0).stdout_eq(str![[r#"
accepted
The Operator sent Task 1 back: `brig-worker attachment 7` prints the feedback, which says what to revise

"#]]);
    builder.runs(&["next"]).code(0).stdout_eq(str![[r#"
accepted
Resumed: this Worker held the Task already
Task 1: Cache the answers
Kind: pull-request
Repository: brig
Priority: normal
Stage: implement
Sent back by the Operator: `brig-worker attachment 7` prints the feedback, which says what to revise. The next Verdict has to be review-first again
Accepted next: implement, plan
Changes:
...
"#]]);
    let feedback = builder.runs(&["attachment", "7"]);
    feedback.code(0).stdout_eq(str![[r#"
accepted
Attachment 7: feedback on Task 1, by the host side

- Name the cache

"#]]);

    let listed = builder.brig(&["task", "list"]);
    listed.stdout_eq("1  claimed by brig-1, implement, sent back  web  brig  Cache the answers\n");
    builder.brig(&["task", "show", "1"]).stdout_eq(str![[r#"
Task 1: Cache the answers
State: claimed
Worker: brig-1
Stage: implement, sent back
...
Verdict 6: review-first, by brig-1
...
  Sent back with the feedback in Attachment 7
Attachments:
...
  7  feedback         by the host side
...
"#]]);
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
  "is_sent_back": true,
...
    "feedback_attachment_id": 7
...
"#]]);

    let api = commit(&builder.agent.clone, &[("api.rs", "2\n")]).unwrap();
    builder.attach("evidence").unwrap();
    builder.uploads().unwrap();
    builder.implements("api", "8", &[]).code(0);
    builder.runs(&["next"]).code(0).stdout_eq(str![[r#"
...
Stage: checks, Change api
Sent back before: the feedback is Attachment 7, and only a Verdict of review-first is accepted
...
"#]]);
    builder
        .attaches("verdict-reasons", "- It has a name\n")
        .unwrap();
    let commits = [commits[0].clone(), api];
    let open = verdict_on(&commits, "open").replace("reasons = 6", "reasons = 9");
    let refused = builder.recommends(&open).unwrap();
    refused.code(1).stdout_eq(str![[r#"
refused: out of order: the Verdict cannot be to open while there is a cause for the Operator's review
Causes:
  the whole Task: sent-back, found by the Coordinator
  api: high-risk, said by this Worker
...
"#]]);
    let first = open.replace("\"open\"", "\"review-first\"");
    builder.recommends(&first).unwrap().code(0);
    builder.brig(&["task", "show", "1"]).stdout_eq(str![[r#"
...
Verdict 8: review-first, by brig-1
  Cause: sent-back, the whole Task, found by the Coordinator
...
"#]]);
}

#[test]
fn feedback_is_read_from_stdin_and_each_decision_is_in_the_history() {
    let (builder, commits) = Builder::waits_for_review().unwrap();
    let home = &builder.agent.home;
    let from_stdin = home.brig(["task", "send-back", "1"]).stdin("--shorter\n");
    from_stdin.assert().code(0).stdout_eq(str![[r#"
Sent back: Verdict 6, by brig-1
Attachment: 7
...
"#]]);
    builder.attach("evidence").unwrap();
    builder.uploads().unwrap();
    builder.implements("api", "8", &[]).code(0);
    builder.attaches("verdict-reasons", "- Shorter\n").unwrap();
    let again = verdict_on(&commits, "review-first").replace("reasons = 6", "reasons = 9");
    builder.recommends(&again).unwrap().code(0);
    builder.brig(&["task", "reject", "1"]).stdout_eq(str![[r#"
Rejected: Verdict 8, by brig-1
...
"#]]);
    builder.brig(&["task", "history", "1"]).stdout_eq(str![[r#"
[..]  socket  added Task 1 to Project web: Cache the answers
[..]  socket  sent Task 1 back to brig-1 for Verdict 6: Attachment 7
[..]  socket  rejected Task 1, held by brig-1, for Verdict 8

"#]]);
    let history = builder.brig(&["task", "history", "1", "--json"]);
    history.stdout_eq(str![[r#"
{
...
      "kind": "task_sent_back",
      "task_id": 1,
      "verdict_id": 6,
      "worker": "brig-1",
      "attachment_id": 7
...
      "kind": "task_rejected",
      "task_id": 1,
      "verdict_id": 8,
      "worker": "brig-1"
...
"#]]);
}

#[test]
fn a_rejected_task_shows_as_rejected_and_every_call_of_its_worker_is_told() {
    let (builder, _) = Builder::waits_for_review().unwrap();
    assert_ne!(builder.hidden_refs().unwrap(), "");
    let reject = ["task", "reject", "1", "--reason", "- We use none"];
    builder.brig(&reject).stdout_eq(str![[r#"
Rejected: Verdict 6, by brig-1
No Session was listening: the Worker is told at its next call

"#]]);
    assert_eq!(builder.hidden_refs().unwrap(), "");
    for (arguments, code) in [
        (&["wait", "--task", "1", "--hold", "1"][..], 0),
        (&["task", "1"], 4),
        (&["stuck", "--task", "1", "--reason", "Why?"], 4),
    ] {
        let told = builder.runs(arguments).code(code);
        told.stdout_eq("no longer held\nTask 1 was rejected: Cache the answers\n");
    }
    let check_in = builder.agent.runs(&["check-in"]).assert();
    check_in.code(2).stdout_eq("").stderr_eq(str![[r#"
Task 1 was rejected: Cache the answers
This Worker no longer holds the Task. Stop work on it now. Do not commit, push or open anything more. Tell the Operator so in one line.

"#]]);

    for more in [&[][..], &["--state", "cancelled"]] {
        let listed = builder.brig(&[&["task", "list"], more].concat());
        listed.stdout_eq("1  rejected  web  brig  Cache the answers\n");
    }
    builder.brig(&["task", "show", "1"]).stdout_eq(str![[r#"
Task 1: Cache the answers
State: rejected
Reason: - We use none
...
"#]]);
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
  "state": "cancelled",
  "is_rejected": true,
...
"#]]);
    builder.brig(&["task", "history", "1"]).stdout_eq(str![[r#"
[..]  socket  added Task 1 to Project web: Cache the answers
[..]  socket  rejected Task 1, held by brig-1, for Verdict 6: - We use none

"#]]);
}

#[test]
fn a_decision_that_cannot_be_made_says_why() {
    let (builder, _) = Builder::waits_for_review().unwrap();
    let home = &builder.agent.home;
    for (arguments, stdin, expected) in [
        (&["send-back", "1"][..], " \n", "`text` is blank"),
        (&["send-back", "9"], "- Nobody", "there is no Task 9"),
        (&["reject", "9"], "", "there is no Task 9"),
    ] {
        let refused = home.brig(["task"]).args(arguments).stdin(stdin).assert();
        refused
            .code(1)
            .stdout_eq("")
            .stderr_eq(format!("error: the Coordinator refused: {expected}\n"));
    }
    let listed = builder.brig(&["task", "list", "--state", "waiting-for-review"]);
    listed.stdout_eq("1  waiting-for-review, held by brig-1  web  brig  Cache the answers\n");
}
