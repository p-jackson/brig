use std::io::{Read, Write};
use std::net::TcpStream;

use anyhow::{Context, Result};
use brig_testkit::{Written, built_program, commit};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::implement::Builder;
use crate::opened::pull_request;
use crate::verdict::verdict_on;

const THE_LEADS_SKILL: &str = include_str!("../../../brig/skills/brig/SKILL.md");

impl Builder {
    fn answers_as_the_lead(&self, command: &str, verdict: &str) -> Result<OutputAssert> {
        let shown = Written::in_markdown(THE_LEADS_SKILL)?.fenced;
        let mut shown = shown.iter().filter(|code| code.contains(command));
        let shown = shown.next().context("the skill does not show it")?;
        let filled = shown
            .replace("<task>", "1")
            .replace("<verdict>", verdict)
            .replace("<text>", "Name the cache");
        let brig = built_program("brig", "brig")?;
        let beside = brig.parent().context("it is in no directory")?;
        let home = &self.agent.home;
        let lead = home
            .command("sh")
            .env("BRIG_HOME", home.path())
            .env("HOME", home.path())
            .args(["-c", "PATH=\"$0:$PATH\"; eval \"$1\""])
            .arg(beside)
            .arg(filled);
        Ok(lead.assert())
    }

    fn waits_for_review() -> Result<(Self, [String; 2])> {
        let (builder, commits) = Self::has_high_risk_and_no_checks_on_api()?;
        let accepted = builder.recommends(&verdict_on(&commits, "review-first"));
        accepted?.code(0);
        Ok((builder, commits))
    }

    fn posts(address: &str, path: &str, cookie: &str, body: &str) -> Result<String> {
        let is_by_the_page = path.starts_with("/in-progress?");
        let kind = if is_by_the_page {
            "application/json"
        } else {
            "application/x-www-form-urlencoded"
        };
        let mut stream = TcpStream::connect(address)?;
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\n\
             Cookie: {cookie}\r\nX-Topcoat-Runtime: {is_by_the_page}\r\nConnection: close\r\n\
             Content-Type: {kind}\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer)?;
        Ok(answer)
    }

    fn approves_on_the_board(&self, verdict: u32) -> Result<String> {
        self.brig(&["board"]);
        let opened = self.agent.home.opened_in_the_browser()?;
        let link = opened.last().and_then(|link| {
            let link = link.strip_prefix("http://")?;
            link.split_once("/sign-in#")
        });
        let (address, link) = link.context("no link was opened")?;
        let signed_in = Self::posts(address, "/sign-in", "", &format!("link={link}"))?;
        let session = signed_in.lines().find_map(|line| {
            let (name, cookie) = line.split_once(": ")?;
            let is_it = name.eq_ignore_ascii_case("set-cookie");
            is_it.then(|| cookie.split(';').next())?
        });
        let session = session.context("no session was given")?;
        let page = format!("/in-progress?task=1&approve={verdict}");
        let page = Self::posts(address, &page, session, "{}")?;
        let seal = page.split_once("name=\"seal\" value=\"");
        let seal = seal.and_then(|(_, rest)| rest.split('"').next());
        let seal = seal.with_context(|| format!("the box has no seal: {page}"))?;
        let body = format!("task=1&verdict={verdict}&seal={seal}&at=/in-progress");
        let answer = Self::posts(address, "/approve", session, &body)?;
        let to = answer
            .lines()
            .find_map(|line| line.strip_prefix("location: "));
        Ok(to.unwrap_or(&answer).to_owned())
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
error: the Coordinator refused: Task 1 is claimed, and only a Task that waits for review can be approved, sent back or rejected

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
fn the_lead_answers_only_the_verdict_that_the_operator_read() {
    let (builder, commits) = Builder::waits_for_review().unwrap();
    for command in ["send-back", "reject"] {
        let other = builder.answers_as_the_lead(command, "5").unwrap();
        other.code(1).stdout_eq("").stderr_eq("");
    }
    let sent_back = builder.answers_as_the_lead("send-back", "6").unwrap();
    sent_back.code(0).stdout_eq(str![[r#"
Sent back: Verdict 6, by brig-1
...
"#]]);
    builder.attach("evidence").unwrap();
    builder.uploads().unwrap();
    builder.implements("api", "8", &[]).code(0);
    builder.attaches("verdict-reasons", "- Named\n").unwrap();
    let again = verdict_on(&commits, "review-first").replace("reasons = 6", "reasons = 9");
    builder.recommends(&again).unwrap().code(0);

    let replaced = builder.answers_as_the_lead("reject", "6").unwrap();
    replaced.code(1).stdout_eq("").stderr_eq("");
    let listed = builder.brig(&["task", "list", "--state", "waiting-for-review"]);
    listed.stdout_eq("1  waiting-for-review[..]\n");
    let rejected = builder.answers_as_the_lead("reject", "8").unwrap();
    rejected.code(0).stdout_eq(str![[r#"
Rejected: Verdict 8, by brig-1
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

fn told_of_an_approval([schema, api]: &[String; 2]) -> String {
    format!(
        "Approved by the Operator: open the pull requests ready for review, not as drafts, from \
         exactly these commits, and then report them with `brig-worker opened`\n  \
         schema  {schema}\n  api  {api}\n\
         An implement or plan Move drops this approval: its commits are ones nobody approved, so \
         the Operator reviews the Task again. When no commit can fix what fails, `brig-worker \
         stuck` keeps the approval\n"
    )
}

#[test]
fn an_approved_task_shows_as_not_yet_opened_until_its_worker_reports_the_pull_requests() {
    let (builder, commits) = Builder::waits_for_review().unwrap();
    let [schema, api] = &commits;
    let guidance = [
        "task",
        "guide",
        "1",
        "--message",
        "- Against the release branch",
    ];
    builder.brig(&guidance);
    let to = builder.approves_on_the_board(6).unwrap();
    assert_eq!(to, "/in-progress?task=1&decided=6#decided");

    let listed = builder.brig(&["task", "list"]);
    listed.stdout_eq(
        "1  claimed by brig-1, open, approved, not yet opened  web  brig  Cache the answers\n",
    );
    builder.brig(&["task", "show", "1"]).stdout_eq(str![[r#"
Task 1: Cache the answers
State: claimed
Worker: brig-1
Stage: open, approved, not yet opened
...
"#]]);
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq(str![[r#"
{
...
  "stage": "open",
...
  "is_approved": true,
...
"#]]);
    for arguments in [
        &["task", "send-back", "1", "--message", "- Name it"][..],
        &["task", "reject", "1"],
    ] {
        let refused = builder.agent.home.brig(arguments).assert().code(1);
        refused.stdout_eq("").stderr_eq(str![[r#"
error: the Coordinator refused: Task 1 is claimed, and only a Task that waits for review can be approved, sent back or rejected

"#]]);
    }

    let approval = told_of_an_approval(&commits);
    let wait = ["wait", "--task", "1", "--hold", "1"];
    let waited = builder.runs(&wait).code(0);
    let waited = String::from_utf8(waited.get_output().stdout.clone()).unwrap();
    let (before, rest) = waited
        .split_once("Read this before you open anything: ")
        .unwrap();
    assert_eq!(before, "accepted\nThe Operator approved Task 1\n");
    let (read, rest) = rest.split_once(" prints what the Operator wrote").unwrap();
    assert_eq!(
        rest,
        format!(" on the Task and you have not read\n{approval}")
    );
    let id = read.trim_matches('`').rsplit(' ').next().unwrap();
    let next = builder.runs(&["next"]);
    next.stdout_eq("...\nRead this before you open anything: [..]\n...\n");
    let guidance = builder.runs(&["attachment", id]).code(0);
    guidance.stdout_eq("...\n- Against the release branch\n");
    let told = format!("accepted\nThe Operator approved Task 1\n{approval}");
    builder.runs(&wait).code(0).stdout_eq(told);
    let next = format!("...\nStage: open\n{approval}Accepted next: opened, implement, plan\n...\n");
    builder.runs(&["next"]).code(0).stdout_eq(next);
    let again = builder.recommends(&verdict_on(&commits, "review-first"));
    let repeated =
        format!("accepted\nStage: open\n{approval}Accepted next: opened, implement, plan\n");
    again.unwrap().code(0).stdout_eq(repeated);

    let other = pull_request("api", 8, schema) + &pull_request("schema", 7, schema);
    builder.opens(&other).unwrap().code(1).stdout_eq(str![[r#"
refused: [..]
Accepted next: opened, implement, plan

"#]]);
    let both = pull_request("api", 8, api) + &pull_request("schema", 7, schema);
    builder.opens(&both).unwrap().code(0);
    let listed = builder.brig(&["task", "list"]);
    listed.stdout_eq("1  complete  web  brig  Cache the answers\n");
    let history = builder.brig(&["task", "history", "1"]);
    history.stdout_eq(format!(
        "...\n[..]  board   approved Task 1, held by brig-1, for Verdict 6: schema at {schema}, \
         api at {api}\n"
    ));
    let history = builder.brig(&["task", "history", "1", "--json"]);
    history.stdout_eq(str![[r#"
{
...
      "door": "board",
      "kind": "task_approved",
      "task_id": 1,
      "verdict_id": 6,
      "worker": "brig-1",
      "commits": [
        {
          "change": "schema",
...
"#]]);
}

#[test]
fn new_commits_drop_an_approval_and_everyone_is_told() {
    let (builder, [schema, api]) = Builder::waits_for_review().unwrap();
    builder.approves_on_the_board(6).unwrap();
    let later = commit(&builder.agent.clone, &[("api.rs", "2\n")]).unwrap();
    builder.attach("evidence").unwrap();
    builder.uploads().unwrap();
    builder.implements("api", "7", &[]).code(0);

    let listed = builder.brig(&["task", "list"]);
    listed.stdout_eq("1  claimed by brig-1, checks api  web  brig  Cache the answers\n");
    builder.brig(&["task", "show", "1"]).stdout_eq(str![[r#"
Task 1: Cache the answers
State: claimed
Worker: brig-1
Stage: checks, Change api
...
Verdict 6: review-first, by brig-1
...
  Approved, and then dropped by a later Move of its Worker: the approval allows nothing any more
...
"#]]);
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    shown.stdout_eq("{\n...\n    \"approval_dropped_at_ms\": [..]\n...\n");
    builder.runs(&["next"]).code(0).stdout_eq(str![[r#"
accepted
Resumed: this Worker held the Task already
Task 1: Cache the answers
Kind: pull-request
Repository: brig
Priority: normal
Stage: checks, Change api
An earlier approval was dropped: this Worker revised the Task after the Operator had approved it. That approval allows nothing any more, and every later Verdict has to be review-first
Accepted next: implement, checks, self-review, verdict, plan
Changes:
...
"#]]);
    let both = pull_request("api", 8, &api) + &pull_request("schema", 7, &schema);
    builder.opens(&both).unwrap().code(1).stdout_eq(str![[r#"
refused: out of order: the Stage of the Task does not accept this Move
Accepted next: implement, checks, self-review, verdict, plan

"#]]);
    let history = builder.brig(&["task", "history", "1"]);
    history.stdout_eq(format!(
        "...\n[..]  board   approved Task 1, held by brig-1, for Verdict 6: schema at {schema}, \
         api at {api}; dropped at [..] by a later Move of its Worker\n"
    ));
    let history = builder.brig(&["task", "history", "1", "--json"]);
    history.stdout_eq("{\n...\n      \"dropped_at_ms\": [..]\n...\n");

    builder.attach("verdict-reasons").unwrap();
    let commits = [schema, later];
    let on_the_new_ones = |recommendation| {
        let verdict = verdict_on(&commits, recommendation);
        verdict.replace("reasons = 6", "reasons = 8")
    };
    let refused = builder.recommends(&on_the_new_ones("open")).unwrap();
    refused.code(1).stdout_eq(str![[r#"
refused: out of order: the Verdict cannot be to open while there is a cause for the Operator's review
Causes:
  the whole Task: approval-dropped, found by the Coordinator
  api: high-risk, said by this Worker
  api: rounds-exhausted, said by this Worker
  api: not-through, found by the Coordinator
Accepted next: implement, checks, self-review, verdict, plan

"#]]);
    let accepted = builder.recommends(&on_the_new_ones("review-first"));
    accepted.unwrap().code(0);
    builder.brig(&["task", "show", "1"]).stdout_eq(str![[r#"
...
Verdict 8: review-first, by brig-1
  Cause: approval-dropped, the whole Task, found by the Coordinator
...
"#]]);
    let shown = builder.brig(&["task", "show", "1", "--json"]);
    let shown = String::from_utf8(shown.get_output().stdout.clone()).unwrap();
    assert!(!shown.contains("approval_dropped_at_ms"));
}
