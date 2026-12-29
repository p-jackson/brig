# Factory loop

Type: grilling
Status: resolved
Blocked by: 03, 06

## Question

What loop does a Worker run on a claimed Task?

- The stages (plan, implement, parallel reviews, Verdict) and what a Worker must report at each one.
- How the parallel reviews run inside a Sandbox, which reviewers there are, and how their findings feed back.
- What makes a Verdict "open a PR" versus "Operator review first", and which reasons are recorded so the Operator can inspect the decision.
- What the Operator can see of a Task in progress.
- How the loop is started and how it picks its next Task.
- What a passed review is worth, given every reviewer runs inside the same untrusted Worker and so the reviews are the Worker's claim about itself.
- What the Verdict rubric decides now that nothing auto-merges: the original's rubric chose between a human and an unattended merge, ours chooses between a human and an unattended PR.
- Which of the author's v2 changes to adopt (a scripted checks gate before review, reviewers chosen by risk, a reason recorded for every escalation).
- Whether a Worker is an interactive session the Operator can watch and type into, or runs headless. The Operator's sketch (typing a slash command into Claude inside the Sandbox) implies interactive; the herdr decision depends on the answer.

Facts from [the Task model](06-task-model.md) that bear on this:

- There are two Task Kinds. A **pull request** Task ends in a Verdict; a **report** Task (research, prototyping) ends when the Worker hands in a report as an Attachment, with no Verdict and no approval step. The loop needs a shape for each.
- A Worker holds one Task at a time and does not choose it: it asks for the next and the Coordinator picks. With the Task it is handed what its dependencies produced (pull request and branch, or report). It must check for itself whether a dependency's pull request has merged, and stack on the branch if not.
- A Verdict is a structured value. "Open the PR" completes the Task once the pull request is open; "Operator reviews first" puts the Task in a waiting state in which the Worker holds its claim and waits. Once the Operator has sent a change back, every later Verdict on that Task returns to the Operator.
- A Worker that cannot carry on enters the same waiting state with a reason and no Verdict.
- Plans, review results and anything else the loop reports are Attachments: text, added and never changed. Which ones each stage requires is this ticket's to decide.
- Workers check in regularly, and learn at a check-in that their Task was cancelled.

## Answer

Settled with the Operator over four rounds. Terms added to `GLOSSARY.md`: Stage, Change, Risk Level, Sensitive Area, Self-review; Attachment gained a label. ADR: [checks and Self-review run inside the Worker and are never re-run on the host side](../../../docs/adr/0004-checks-and-self-review-run-inside-the-worker.md).

### What the loop is for

- **Hands-off, with a way in.** The loop lets the Operator leave a Worker to drive itself. Being able to get into a running Worker and interfere is a stated value, not a convenience.
- **The skill is the preference.** The loop skill that ships in the kit is the Operator's preference for how work is driven. How work is done in a repository comes from that repository's own files (agent instructions, pull request templates, verification skills). Nothing is stored per Repository, in the Coordinator or anywhere outside the repository's git.
- **Advice, not a control.** Every check and review runs inside the untrusted Worker, so its results are the Worker's claim about itself. The Coordinator verifies shape and never honesty. The controls are elsewhere: nothing merges without the Operator, and approve is board-only.
- **One preference in the skill itself.** When a Task's work is too big for one pull request, the Worker splits it into a stack with `gh stack`.

### The session

- A Worker is an interactive Claude Code session in a host pane, one pane per Worker, started by the Operator. Headless is not a v1 mode.
- `/brig-work` takes one Task, carries it through, and stops. `/brig-work loop` keeps taking Tasks, idling and checking in when none is claimable. The Coordinator picks the Task, as the Task model set out.
- What the Operator types into the pane is invisible to the Coordinator. The Operator can change a Worker's approach, but cannot make it skip a Stage, because the Coordinator refuses the move. To leave the loop, release or cancel the Task from the host side.

### Stages

- **Pull-request Task.** plan, then for each Change in order: implement, checks, Self-review; then one Verdict for the Task.
- **Report Task.** plan, investigate, report. No checks, no Self-review, no Risk Level, no Verdict. Handing in the report completes the Task; the Lead reads it and is the check on it.
- **The Coordinator holds the order.** A fixed Stage list per Task Kind. It refuses a move that skips a Stage, lacks its Attachment, or carries a structured value that is missing or stale (checks reported for a commit that is no longer the latest).
- **No intake Stage and no approval of the plan.** The Lead's planning did the intake.

### Plan

- May be thin when the Task already carries a plan. It always states acceptance criteria, each with how it will be verified, and its assumptions.
- Decides whether the work is one Change or a stack, and may revise the split during implementation.
- For each Change it sets the Risk Level (low, medium or high, with reasons), the Sensitive Areas it touches, and whether it touches the interface.
- Risk Level can be raised later but never lowered. The host side may set a minimum when it creates the Task. The Task's Risk Level is the highest of its Changes.

### Checks

- The instruction is "run this repository's verification as its agent instructions describe". There is no discovery step at plan time and no convention of Brig's own. A skill named `verify` is not keyed on, because Claude Code has a built-in `/verify`.
- If the instructions name nothing, the Worker falls back to the repository's CI configuration, and failing that reports "no checks found", which passes. That fact goes in the Verdict's reasons but does not by itself send the Change to the Operator.
- Checks must pass on a Change's current commit before any reviewer runs on it.

### Self-review

- **Reviewers.** Claude Code's built-in code review on every Change, at an effort matching the Change's Risk Level and never `max` or `ultra`. Its built-in security review when the Risk Level is medium or high or the Change touches a Sensitive Area. One Brig skill, `brig-review-interface`, when the Change touches the interface; it is dropped if Claude Code ever ships its own.
- **Wait for all.** Every selected review must report before the Stage can end. The order is the skill's business: one after another in v1, in parallel if Claude Code comes to support it.
- **Pass or changes.** The built-ins give no verdict, so the Worker's session derives one. Code review: any Important finding means changes; Pre-existing and Nit findings are recorded and do not block. Security review: a finding blocks only if it is a real problem this Change introduced.
- **Stacked on a dependency.** The security review always compares against `origin`'s default branch and cannot be narrowed, so on a Task built on an unmerged dependency it also reads the dependency's work. Findings there are recorded as not this Task's and do not block.
- **Interface review.** Must try to run the application and look at it, using what the repository provides, and must say plainly when it could not. That is recorded in the Verdict's reasons and does not by itself force the Operator's review. It depends on the repository having instructions that let an agent check its work visually.
- **Rounds.** Three rounds of checks plus Self-review per Change, fixed in the skill. A failed check uses a round. The session that implemented the Change fixes it and records what it did about each finding. When rounds run out the Verdict is "Operator reviews first", naming the findings still open.

### Verdict

- One per Task, however many Changes. Applied by a fresh subagent, not the session that wrote the code.
- **Default: open the pull request.** The choice is between the Operator and an unattended pull request, not an unattended merge, so the skill is told not to send a Change to the Operator just to be safe.
- **"Operator reviews first" only for a named cause:** a Risk Level of high; a Sensitive Area touched; an acceptance criterion not met; a blocking finding left open; rounds exhausted; an assumption that is really a product decision. The Task model adds one the Coordinator applies itself: the Task was sent back before.
- **It points at what to read.** The reasons say why, list each criterion as met or not and how that was checked, and name which Changes the Operator needs to look at and which files. A stack with one risky Change sends the Operator to that Change.
- **A stack waits as a unit.** Nothing is opened until the Operator decides, because the Changes above a risky one are built on it.

### Sensitive Areas

- The skill carries one fixed list. A repository extends it only through its own agent instructions.
- Touching one does two things: adds the security review, and makes the Verdict "Operator reviews first".
- The contents of the list are [Sensitive Area list](19-sensitive-area-list.md)'s to decide. The starting point is the inspiring project's: money, access or identity; deploy, CI or hosting; a schema change, sent email, production data or a new dependency.

### What each Stage reports

Each move carries a small structured value the Coordinator checks and a prose Attachment it does not read. For a pull-request Task every value after the plan also names its Change.

| Stage | Structured value | Attachment |
|---|---|---|
| Plan | per Change: Risk Level, Sensitive Areas, interface yes or no | acceptance criteria, assumptions, risk reasons, the split |
| Implement | commit id | evidence for each criterion |
| Checks | pass, fail or none found; commit id; round | what was run and a summary of its output |
| Self-review | per reviewer: pass or changes; round | findings and notes, one per reviewer |
| Verdict | the recommendation and its causes | why, criteria met or not, which Changes and files to read |

- Every Attachment opens with a summary of three to five bullets.
- Every Attachment carries a label from a fixed list: plan, evidence, checks, self-review, Verdict reasons, follow-ups, report, feedback. The Coordinator files by label and still never reads the text.
- This, plus the Worker's last check-in, is everything the board can show of a Task in progress. The live detail is the pane.

### Waiting and coming back

- A stuck Worker gives a reason and waits. It may resume by itself, because the Operator may have unstuck it by typing in the pane as easily as through the host CLI.
- A Task waiting on a "review first" Verdict moves only on the Operator's recorded decision.
- After a send-back, the Worker re-enters at implement for the Changes the feedback touches, with a fresh three rounds, and gives a new Verdict. The plan is not redone; if the feedback changes the scope the Worker adds a revised plan as a new Attachment. Changes above a revised one are rebuilt on it and re-checked, and re-reviewed only if their own content changed.

### Follow-ups

- Pre-existing findings and other work a Worker notices go in a "follow-ups" Attachment. A Worker still never creates a Task.
- The Operator triages them. The Lead never acts on them unprompted; when the Operator asks it to turn some into Tasks, it reads them under the rules [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) already set for Worker-written text.
- The board needs a view of every follow-ups Attachment across Tasks, because the Operator may never open a Task whose pull request opened unattended.

### Facts about the built-in reviews

From Claude Code's documentation and the installed 2.1.358 binary, looked up during this ticket.

- `/code-review` is a bundled skill that Claude may start itself. `/security-review` is a built-in command also available through the Skill tool. Neither needs installing. ([code review](https://code.claude.com/docs/en/code-review-local.md), [skills](https://code.claude.com/docs/en/skills.md), [commands](https://code.claude.com/docs/en/commands.md))
- In a terminal `/code-review` runs as a background fork, and a second one started meanwhile is forced into the foreground. Running two reviews at once is not documented.
- `/code-review` takes a branch, commit range, path or pull request number and an effort level, and labels findings Important, Pre-existing or Nit. `/security-review` takes no arguments, compares the branch with `origin`'s default branch, and needs an `origin` remote. Neither has a documented pass/fail result or output schema.
- There is no built-in interface, accessibility or design review.
- **Known fragility.** The loop reads prose output that has no documented contract, so a Claude Code update can change it. The spec records this and does not design around it.

### Considered and dropped

- Headless Workers: nothing to watch or type into, and they need a host-side supervisor that is out of scope.
- Re-running checks on the host side or somewhere isolated: see the ADR.
- Preferences held by the Coordinator per Repository, or a Brig file committed to each repository: the Operator's only preference is the loop itself, and repositories already say how work is done in them.
- Brig's own code and security reviewers: Claude Code has both built in.
- Working out the check commands at plan time, or keying on a skill named `verify`.
- One pass of checks and Self-review over a whole stack: CI runs per pull request, and reviewing small pull requests separately is the point of a stack.
- A Verdict per Change, letting the lower part of a stack open while a risky part waits.
- A repository with no checks, or an interface that could not be run, forcing the Operator's review.
- Any automatic route from a Worker's follow-ups to a new Task.

### Passed to other tickets

- **[Sensitive Area list](19-sensitive-area-list.md)**: the contents of the list, after [Risky areas for autonomous changes](20-risky-areas-for-autonomous-changes.md).
- **[Getting work out](09-getting-work-out.md)**: how a stack is opened after the Verdict, after [gh stack](18-gh-stack.md); the security review's need for an `origin` remote.
- **[Board](11-board.md)**: the Stage report above is what it can show; the follow-ups view; a Verdict that points at particular Changes.
- **[herdr integration](12-herdr-integration.md)**: Workers are interactive, one host pane each.
- **[Worker provisioning](10-worker-provisioning.md)**: the kit carries the `brig-work` skill and `brig-review-interface`; the built-in reviews come with Claude Code.
- **[Sandbox reuse](16-sandbox-reuse.md)**: whether the session's context is cleared between Tasks under `/brig-work loop`.
- **The Coordinator's interface** (map, not yet specified): Stage moves with their structured values, a stuck Worker resuming by itself, and Attachment labels are added to the Worker operations, and so to the surface that is hardened and fuzzed.
- **The host CLI and the Lead's skills** (map, not yet specified): a minimum Risk Level when creating a Task; turning follow-ups into Tasks at the Operator's direction.

## Comments

- **From [External Tickets](13-external-tickets.md).** There is still no intake Stage, but a Task with a Ticket may have no description, and its Worker reads the Ticket from the tracker during the plan Stage and again whenever it needs to ([ADR](../../../docs/adr/0005-worker-reads-its-ticket-from-the-tracker.md)). The plan Attachment is the record of what it read. A Worker that cannot read its Ticket says it is stuck. The pull request mentions the Ticket: a closing word by default, a non-closing one when the Task is marked "part of" its Ticket.
- **From [Getting work out](09-getting-work-out.md).** "Nothing is stored per Repository" gains one exception: path rules that force the Operator's review, which are Brig's defaults plus additions made when a Repository is registered, held in the Coordinator. The Coordinator now refuses a Verdict of "open the pull request" when the Worker's own values name a cause (a Risk Level of high, a Sensitive Area) or a Change touches a matching path, as well as when the Task was sent back before. A stack is opened with `gh pr create` per Change and then `gh stack link`; before the Verdict only commands that do not push may run. Pull requests opened unattended are drafts. A Verdict's commit ids are what an approval covers ([ADR](../../../docs/adr/0007-workers-push-and-open-their-own-pull-requests.md)).
- **From [Sandbox reuse](16-sandbox-reuse.md).** `/brig-work loop` is removed. Every newly claimed Task is worked by a new Session, and the loop is `brig worker open --loop` on the host side, which starts a Session with `/brig-work` as its first prompt and ends it when the Worker no longer holds a Task ([ADR](../../../docs/adr/0009-one-session-per-task-looped-from-the-host-side.md)). `/brig-work` takes one Task and stops. At the start of a newly claimed Task `brig-worker` resets the clone and the skill then checks out the starting point from `origin`. A Session must finish everything it has to say about a Task before the report that completes it. Auto-memory is off in every Worker.
- **From [Board](11-board.md).** Each Follow-up is now its own Attachment, not one list per Task, so the Operator can deal with them one at a time. The board shows a stuck Worker's question but takes no guidance; the Operator answers in the pane and the Worker resumes by itself.
- **From [Sensitive Area list](19-sensitive-area-list.md).** The cause "an assumption that is really a product decision" is replaced by a declared **Judgement Call**: a choice nothing had settled, with a named alternative, that later work will have to live with, of kind product or design. It forces the Operator's review and adds nothing to Self-review. The plan's structured value gains Judgement Calls per Change; they and Sensitive Areas are add-only until the Verdict, and the Verdict's subagent may add to them. The Coordinator now refuses "open the pull request" for a declared Judgement Call as well. Path rules are called **Watched Paths**, and a match also adds the security review: the Coordinator's answer to the implement report names what matched. Every Sensitive Area still does both things, and touching one never changes the Risk Level. The list is twelve areas, worded in that ticket.
- **From [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md).** What this ticket calls a Stage move, or a Stage's report, is now a **Move**. Changes to the loop:
  - A pull-request Task gains a sixth Stage, open, from an accepted "open" Verdict or an approval to the Move that reports the pull requests. A report Task has two Moves, plan and report, and none for investigate.
  - Self-review is one Move that carries every required reviewer's result. The interface review has a third result, "could not run", which counts as pass.
  - The Worker sends no round number. The Coordinator numbers rounds and does not cap them, so three stays the skill's rule.
  - A Self-review result stays good while the Change's own diff is the same, which the Coordinator decides from a fingerprint of the diff.
  - Values are added between Moves with one call, `Declare`. The split is revised by a second plan Move, and a cause declared on a Change that is later dropped stays on the Task.
  - The Verdict Move states only three causes: a criterion not met, a blocking finding left open, rounds exhausted. "Review first" with no cause at all is refused, so a Worker with a doubt that fits none says it is stuck.
  - When a Change cannot get through, the Worker stops there and gives a "review first" Verdict, with the Changes above it unbuilt.
  - Check-ins come from a Claude Code hook, not from the skill's instructions. Rests on [Hook trial](36-hook-trial.md).
