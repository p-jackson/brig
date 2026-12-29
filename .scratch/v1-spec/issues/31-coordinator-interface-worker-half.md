# Coordinator interface: Worker half

Type: grilling
Status: resolved

## Question

Decide what `brig-worker` can ask of the Coordinator: every call on a Worker port, its request and response fields, what the Coordinator checks before it answers, and what it writes down. The frame is settled: unary gRPC calls from `.proto` files on tonic and prost ([Engineering baseline](14-engineering-baseline.md)), one port and one token for each Worker, and a fixed list of what a Worker may do and read ([Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)). The message shapes follow the schema rules the strict codec needs, which [Interface limits and refusals](33-interface-limits-and-refusals.md) fixes together with the sizes, rates and statuses. The host side's calls are [Coordinator interface: host half](32-coordinator-interface-host-half.md).

What closed tickets have already put on this half:

- **Getting a Task.** The answer to "next Task" says newly claimed, resumed or none, and a Session picks up the Task its Worker already holds. The Worker reports its starting commit, which would answer where a Task's first Change starts for the path check. A Worker may have no Repository. The `brig-worker` version and kit hash are noted at every claim, and a Worker's protocol version is checked. ([Sandbox reuse](16-sandbox-reuse.md), [Getting work out](09-getting-work-out.md), [Worker provisioning](10-worker-provisioning.md), [Usage accounting](29-usage-accounting.md))
- **What a Worker reads of its Task.** The host-written fields, among them the Ticket identifier, the "part of" mark and a description that is optional when a Ticket is given, the plan of its Task's Project, and another Worker's text only along a dependency. ([Task model](06-task-model.md), [External Tickets](13-external-tickets.md), [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md))
- **Stage moves** with their structured values, in the order the Coordinator holds, checked for shape and never for honesty. ([Factory loop](07-factory-loop.md))
- **What a Change declares.** A Sensitive Area value is one of twelve fixed names or one a repository's own instructions define. A Judgement Call carries a kind (product or design) and two sentences, what was chosen and what was rejected. Both lists are add-only until the Verdict. The answer to an implement report names the Watched Paths that matched and the files. A declared area or a match makes a security review result required on the current commit. ([Sensitive Area list](19-sensitive-area-list.md))
- **The Verdict.** "Open the pull request" is refused for causes the Coordinator can see, a declared Judgement Call included. The Coordinator fetches a Change by its commit id, never by branch name, so that only the ref it names is written. ([Getting work out](09-getting-work-out.md), [Sensitive Area list](19-sensitive-area-list.md), [GitHub hand-in trial](23-github-hand-in-trial.md))
- **Waiting for the Operator.** A blocking wait for the decision, held as a long poll. ([Getting work out](09-getting-work-out.md))
- **Handing in.** A completion report that gives each pull request with its head commit, and for a report Task a report that may name one commit. ([Getting work out](09-getting-work-out.md))
- **Attachments.** Labelled, uploaded through a service of its own, and one Attachment for each Follow-up. ([Factory loop](07-factory-loop.md), [Engineering baseline](14-engineering-baseline.md), [Board](11-board.md))
- **Stuck and check-in.** A Worker says it is stuck and resumes by itself. A check-in is `brig-worker`'s deliberate call and is where a Worker learns of a cancel. ([Factory loop](07-factory-loop.md), [Telling the Operator](25-telling-the-operator.md), [Usage accounting](29-usage-accounting.md))
- **Usage.** OpenTelemetry's logs service is a third service on the port, read by a lenient decoder of its own, callable while the Worker holds no Task and always answered with success once decoded. Its message types come from four upstream `.proto` files generated beside Brig's own without the strict codec. A Session that is never given a prompt still sends one row. ([Usage accounting](29-usage-accounting.md), [Usage export trial](30-usage-export-trial.md))

## Answer

Settled with the Operator over three rounds and one correction. Terms added to `GLOSSARY.md`: Claim, Move, Decision. No ADR: nothing here is both hard to reverse and surprising, and the hard choices beneath it already have theirs. One piece rests on a trial still to run: [Hook trial](36-hook-trial.md).

### Words

- **Move.** A Worker's statement that a Stage of its Task has ended, with that Stage's values and the Attachments it rests on. Closed tickets say "Stage move" and "Stage report" for the same thing; "report" stays the Task Kind and the document.
- **Claim.** A Worker's hold on a Task. A Task released and taken again is under a new Claim.
- **Decision.** The Operator's answer to a "review first" Verdict: approve, send back or reject. Release is not one.

### The calls

A Worker port carries three services: Brig's Worker service, the Attachment upload, and OpenTelemetry's logs service for Usage ([Usage accounting](29-usage-accounting.md)). Brig's own two hold nineteen calls. The names are working names; the `.proto` files fix them.

| Group | Calls |
|---|---|
| Session | `Hello`, `NextTask`, `ConfirmStart`, `CheckIn`, `Wait`, `Stuck`, `Resume` |
| Reads | `ListProjectTasks`, `GetTask`, `GetAttachment` |
| Additions | `Declare` |
| Moves | `Plan`, `Implement`, `Checks`, `SelfReview`, `Verdict`, `Opened`, `Report` |
| Upload | `AddAttachment` |

- **One typed call for each Move**, each with its own request message. There is no generic "report a Stage" call and no `oneof` of Moves.
- **A call names its Task by id and nothing more.** The Coordinator refuses it when the caller does not hold that Task. There is no number for a Claim.
- **`brig-worker` keeps no state between invocations**, with one exception: the time of its last check-in.
- **With no Task held**, only `Hello`, `NextTask` and `CheckIn` are answered.
- **Every answer to a call that names a Task says whether the caller still holds it.** That is how a Worker learns of a cancel, a reject or a release.
- **A Move identical to the last accepted one** is answered again in the same way, so a retry after a lost answer is not refused as out of order.
- **The Coordinator never rewrites what a Worker said.** It refuses and says why.

### Stages and Moves

- **Pull-request Task.** Six Stages: plan, implement, checks, Self-review, Verdict, open. Six Moves end them. Open is new as a Stage: it runs from an accepted "open" Verdict or an approval to the `Opened` Move.
- **Report Task.** Three Stages and two Moves. The plan Move ends plan, and the Task then sits in investigate until the report Move, which ends it and completes the Task.
- **Order within a Change.** Implement, then checks, then Self-review. Across Changes only the base rule below holds, so a Worker may build a whole stack before it checks any of it.

### Versions and the self-check

- **Protocol version.** `brig-worker` sends it with every call and the Coordinator checks it straight after the token. A mismatch is refused on every call, with the message that the Worker must be recreated.
- **`brig-worker` version and kit hash.** The Coordinator uses what the host side recorded at `brig worker add` and copies it to each Claim. The Worker never reports them.
- **`Hello`** is the call behind the self-check in `brig worker add`. It answers with the Worker's name and Repository.

### Getting a Task

- **`NextTask`** claims and resumes. The answer is none, newly claimed or resumed. A Worker that already holds a Task gets that Task as resumed. The Coordinator picks as [Task model](06-task-model.md) set out.
- **With a Task the answer carries:**
  - the host-written fields: title, description, Task Kind, Repository, priority, Ticket identifier, "part of" mark, minimum Risk Level;
  - each dependency with what it produced: the pull request, branch and head commit of each Change, or the report;
  - the Task's standing: its Changes with their values and results, whether it is stuck, whether it was sent back before, and the Decision if there is one;
  - the Moves the Coordinator would accept next, so a resuming Session does not work out for itself where it is.
- **`ConfirmStart`** is made by `brig-worker` once the clone reset has succeeded. Until then `NextTask` keeps answering "newly claimed", so a reset that died half-way runs again.

### Reads

The Project's plan can be large, so it is not part of the `NextTask` answer.

- **`ListProjectTasks`**: every Task in the caller's Project with its title, Task Kind, Repository, state, holder, dependencies, priority and Ticket identifier. No descriptions.
- **`GetTask`**: one Task's host-written fields in full, and its list of Attachments. Worker-written entries (Attachments, Verdict reasons, stuck reasons) are listed only for the caller's own Task and its direct dependencies.
- **`GetAttachment`**: one document's text, under the same rule.
- On its own Task a Worker also reads what an earlier Claim left, marked with that Worker's name.
- The scope is [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)'s, unchanged.

### Attachments

- **Uploaded first, named by the Move.** `AddAttachment` carries the Task, a label, the Change's key or none for the whole Task, and the text. It returns an id.
- **A Move names the ids it rests on.** The Coordinator checks that each is on this Task, was written under this Claim, has the label the Move needs, and has not been used by an earlier Move. The board opens the right document from a result this way.
- **Labels a Worker may use:** plan, evidence, checks, self-review, Verdict reasons, follow-up, report. Feedback is the host side's.
- **Follow-ups and a revised plan need no Move.**
- **The same text again**, with the same label and Change, returns the same id, so a retry does not use up the cap.

### Changes

- **Keys.** In the plan Move the Worker gives each Change a short key (`schema`, `api`). Every later call, the hidden ref and the board use it.
- **The plan Move** carries, for each Change in order, its key, Risk Level, Sensitive Areas, Judgement Calls (kind, what was chosen, what was rejected) and whether it touches the interface, and names the plan Attachment. A Sensitive Area is one of the twelve fixed names or a short name the repository's own instructions define. A Change below the Task's minimum Risk Level is refused.
- **Revising the split** is a second plan Move with a new plan Attachment. It is accepted whenever an implement Move is.
  - A key that stays keeps its values and results. The new plan may add to its values and never take away.
  - A new key starts fresh.
  - A dropped key loses its results. Every Sensitive Area and Judgement Call declared on it stays on the Task and still forces "review first", so a cause cannot be shed by re-splitting.
- **`Declare`** adds to one Change between Moves: a higher Risk Level, a Sensitive Area, a Judgement Call, or "touches the interface". Nothing is lowered or removed. It is not a Move and needs no Attachment. The Verdict's subagent uses it before the Verdict Move.
  - Raising the Risk Level, adding an area or marking the interface makes that Change's Self-review Move due again, because it changes which reviews are required or at what effort.
  - A Judgement Call changes nothing about Self-review.

### Implement

- **The Move** carries the Change's key, its head commit and its base commit, and names the evidence Attachment.
- **Where a Change starts is the Worker's word, checked for shape.** This settles what [Getting work out](09-getting-work-out.md) left open.
  - The Coordinator fetches the head by id into the Change's hidden ref, inside the call. A failed fetch is a refusal the Worker may retry.
  - The base must be an ancestor of the head.
  - For a Change above another, the base must be the recorded head of the one below. When a lower Change moves, the ones above fall due again by this rule alone.
  - For the first Change the base is whatever the Worker says.
- **The Change's own diff** is base to head. The answer names the Watched Paths that matched, their labels and the files.
- **The limit.** A Worker could name a later base to hide a file. Watched Paths catch misjudgement, as they always did.

### Checks and Self-review

- **The checks Move** carries the Change, its commit, the result (pass, fail or none found) and the checks Attachment. The commit must be the Change's recorded head.
- **The Self-review Move** is accepted only when checks passed or found none on the Change's head. It carries one result for each reviewer, each with its own Attachment. A Move with a required result missing is refused, which is "wait for all".
  - Code review: always required. Pass or changes.
  - Security review: required from a medium Risk Level, with a declared Sensitive Area, or with a Watched Path match. Pass or changes.
  - Interface review: required when the Change touches the interface. Pass, changes, or "could not run", which counts as pass.
- **What a result is tied to.**
  - A checks result is tied to the commit id, always.
  - A Self-review result is tied to a fingerprint of the Change's own diff: git's patch id with whitespace kept (`git patch-id --verbatim`). A Change rebuilt on a revised one below, with the same fingerprint, needs new implement and checks Moves and no new Self-review. This is [Factory loop](07-factory-loop.md)'s "re-reviewed only if their own content changed", decided by the Coordinator and not on the Worker's say.
- **Rounds.** A round is each checks Move on a Change. The Coordinator numbers them, the Worker sends no number, and the answer states it. Numbering starts again after a send-back. The Coordinator does not cap rounds: three stays a rule of the skill, so the Operator can tell a Worker in its pane to try once more.

### Verdict

- **The Move** carries the recommendation; for each Change its commit, whether the Operator should read it and which files; the Verdict reasons Attachment; and any of three causes only the Worker can state: a criterion not met, a blocking finding left open, rounds exhausted.
- **The Worker does not restate what the Coordinator holds.** The answer lists every cause and who said it.

| Cause | Who says so |
|---|---|
| Risk Level of high, Sensitive Area, Judgement Call | The Worker, by its declared values |
| A criterion not met, a blocking finding left open, rounds exhausted | The Worker, in the Verdict Move |
| Watched Path, sent back before, a Change that is not through | The Coordinator |

- **Through.** A Change is through when it has a current implement Move, checks that passed or found none on its head, and a current Self-review in which every required result passes.
- **"Open" needs every Change through**, and is refused when any cause exists.
- **"Review first" needs less**, so that a stack that did not get through can still reach the Operator:
  - a Change that is not through needs only a current implement Move;
  - Changes above it may be unbuilt, and the Verdict names no commit for them. The Worker stops at the Change it could not get through and does not build on a broken base;
  - every Change below it must be through.
- **"Review first" with no cause at all is refused.** A Worker with a doubt that fits no cause says it is stuck.
- **A named commit that is not the Change's recorded head is refused.**
- **Amends [Sensitive Area list](19-sensitive-area-list.md).** It left failed checks and open findings to the Worker to state. They are the Worker's own values, like a high Risk Level, so the Coordinator now holds "a Change is not through" as a cause itself.

### Waiting and stuck

- **`Wait`** is the long poll, used after a "review first" Verdict and after `Stuck`. It returns when:
  - a Decision is recorded;
  - the Task is cancelled or released;
  - the host side adds an Attachment to the Task, which covers feedback and any guidance;
  - the hold runs out, answered as "nothing yet".
- It answers at once when the Task is not waiting for anything.
- **A Session counts as listening while a `Wait` is held.** That is what approve on the board reports.
- **`Stuck`** carries a short plain-text reason kept on the Task, not an Attachment. It is accepted at any point while a Task is held, before `ConfirmStart` (a failed reset) and in the open Stage included. Every reason is kept with its time.
- **Being stuck ends** with `Resume` or with the Worker's next accepted Move, whichever comes first.
- **After a send-back** the Coordinator accepts a plan Move, an implement Move on any Change, and `Declare`. Results on Changes that did not move stand.
- **After a reject** every call is answered with "no longer held".

### Handing in

- **The `Opened` Move** gives each Change's pull request URL, branch name and head commit.
  - Checks: one entry for each Change the Verdict named, each URL in the Task's Repository on `github.com`, each head commit equal to the Verdict's.
  - It is accepted only in the open Stage. It completes the Task and ends the Claim.
  - A Task that updates its dependency's pull request gives that pull request's URL with the new head commit.
- **When opening fails.**
  - A fix that needs new commits: an implement Move is accepted in the open Stage. It drops the accepted Verdict and any approval, and the Task goes back through checks to a new Verdict.
  - A failure commits cannot fix: `Stuck`, which leaves the approval standing.
- **The report Move** names the report Attachment and may carry one commit and one branch name.
  - The commit is accepted only from a Worker with a Repository. It is fetched inside the call and kept until the host side deletes it.
  - The branch name is given when the Worker pushed a prototype branch because the Task asked for one.
  - It completes the Task and ends the Claim.
- **A report Task's plan Move** names only the plan Attachment.

### Check-ins

- **What counts.** Every accepted call on Brig's own two services is a check-in. `CheckIn` is the bare call for when there is nothing else to say. The Usage export still never counts.
- **What makes them happen.** `brig worker add` writes a `PostToolUse` hook into the Sandbox's Claude settings that runs `brig-worker check-in`.
  - The command limits itself to one call every 5 minutes, by a timestamp file.
  - When the Task is no longer held it tells the model so through the hook's error output.
- **Why.** Without the hook a long implement Stage with no `brig-worker` call raises a false "Worker silent" Alert at 15 minutes, and a cancel waits for the Stage to end.
- **Known gap.** No hook fires on a clock, so one tool call longer than 15 minutes still reads as silent.
- **Not a control.** A Worker can switch hooks off. It then reads as silent, which is the right signal.
- **Rests on [Hook trial](36-hook-trial.md).** If the hook does not work as hoped, the choice comes back to the Operator.

### What the Coordinator writes down

- Every accepted Move with its time, its values and its Attachment ids.
- Every `Declare`.
- Every stuck reason with its time.
- Each Claim, with the `brig-worker` version and kit hash.
- Each Worker's last check-in.
- For each Change: its key, base, head, fingerprint and Watched Path matches.
- How a refusal is recorded is [Interface limits and refusals](33-interface-limits-and-refusals.md)'s.

### Facts found during this ticket

From Claude Code's [hooks reference](https://code.claude.com/docs/en/hooks.md), [hooks guide](https://code.claude.com/docs/en/hooks-guide.md) and [settings](https://code.claude.com/docs/en/settings.md), and git 2.56.1 on this machine.

- **No hook fires on a clock.** `PreToolUse` and `PostToolUse` fire on every tool call, and hooks from settings files "also run inside subagents".
- **A hook can tell the model something.** On `PostToolUse`, exit code 2 "shows stderr to Claude; the tool already ran", and `additionalContext` is added beside the tool result.
- **Hooks are synchronous by default**, with a 600-second default timeout that can be set for each hook. `"async": true` runs one in the background, and it then cannot steer Claude.
- **Nothing built in rate-limits a hook.**
- **User-level settings apply to every session**, and `disableAllHooks` switches every hook off.
- **Not documented:** whether hooks load when a Session starts as `claude "/brig-work"`, whether they fire inside a skill that runs as a fork, and whether a `PostToolUse` hook can end the current turn.
- **`git patch-id --verbatim`** exists in git 2.56.1 and does not strip whitespace.

### Considered and dropped

- **A number for each Claim**, carried in every call, so that a process left over from before a release could not write into the same Task's next Claim. The guard works only if the model copies the number into every command. Without it a stale Move is refused by Stage order, and a stale Attachment is only labelled text.
- **One generic call for every Move.**
- **One call for each reviewer's result.** "Wait for all" would need a rule of its own.
- **A Move for the investigate Stage.** It would have nothing to carry.
- **The Project's plan inside the `NextTask` answer.** Its size has no bound.
- **Attachments matched to a Move by label alone.**
- **A dependency's recorded commit as the first Change's base.** It breaks once the dependency has merged, because the Coordinator tracks no merges.
- **A "carried over" Self-review result that the Worker claims.**
- **The Coordinator capping rounds at three.**
- **Requiring every Change to be built and checked before any Verdict.** A Worker would build the rest of a stack on a Change it could not fix.
- **The Worker restating causes the Coordinator already holds.**
- **Check-ins left to the skill's instructions**, and a heartbeat process inside the Sandbox, which would beat while the model was hung.

### Passed to other tickets

- **[Coordinator interface: host half](32-coordinator-interface-host-half.md)**: the stored state above; whether approve is offered for a Verdict that left a Change not through or unbuilt; guidance to a stuck Worker arriving as a host-side Attachment; the open Stage; causes kept on a Task after their Change was dropped.
- **[Interface limits and refusals](33-interface-limits-and-refusals.md)**: the caps on every text field and list here (keys, stuck reasons, Judgement Call sentences, custom area names, file lists, the number of Changes); how long `Wait` holds; the status of each refusal; the implement and report Moves take as long as a fetch.
- **[Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md)**: the `brig-worker` command names; `brig worker add` writing the hook; the skill's use of `Declare`, of the "accepted next" list and of `Stuck` for a doubt that fits no cause.
- **[Hook trial](36-hook-trial.md)** (new): whether the hook loads, fires and reaches the model.
- **Closed tickets amended**, each with a comment: [Factory loop](07-factory-loop.md), [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md), [Getting work out](09-getting-work-out.md), [Worker provisioning](10-worker-provisioning.md), [Board](11-board.md), [Sandbox reuse](16-sandbox-reuse.md), [Sensitive Area list](19-sensitive-area-list.md), [Telling the Operator](25-telling-the-operator.md), [Usage accounting](29-usage-accounting.md).

## Comments

### 2026-12-29: from Interface limits and refusals

From [Interface limits and refusals](33-interface-limits-and-refusals.md). Five points settled for this half. "No longer held" is an ordinary answer for a Task the Worker held under its latest Claim, and nothing is recorded; a Task it never held is a Refusal, `PermissionDenied`, the same whether or not the Task exists. The protocol version travels as a request header. Every call is safe to send twice: an identical repeat of the last accepted `Stuck`, `Resume`, `Declare` or `ConfirmStart` is answered the same way. `Wait` holds for at most 9 minutes, a second `Wait` on the same Task ends the older one, and a stopping Coordinator answers it "try again". A failed fetch inside an implement or report Move is `Unavailable`, which `brig-worker` retries by itself for up to 90 seconds. The caps on every text field and list are in that ticket's table.
- **From [Hook trial](36-hook-trial.md).** The check-in hook stands: it loads, fires in the main Session, in subagents, in fork skills and in the built-in reviews, costs about 6 ms, and exit 2 puts the message in front of the model, which stopped at once. Two facts bear on what is written here. A `PostToolUse` hook does not fire for a tool call that fails. And a message spoken inside a subagent reaches the main Session only as the subagent's report, which matters with a 5-minute limit. Both choices are noted on [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md).

- **From [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md).** Two amendments. `brig-worker check-in` keeps three facts between invocations, not one: the time of its last check-in, the time of its last failed try, and the Task it was told is no longer held, which it repeats at every firing until the next `brig-worker next`. And `CheckIn`'s answer names the Task the Worker holds, or the id and title of the Task it last held and how that Claim ended (cancelled, rejected or released), so the hook's message can name it. The command names over the nineteen calls are in that ticket's table: eighteen commands, with `next` doing `NextTask`, the reset and `ConfirmStart`.

- **From [Spec open points](39-spec-open-points.md)**, settled on 2026-12-29. Two additions. An implement Move in the open Stage that drops an approval sets an "approval dropped" mark on the Claim; it is a tenth cause, stated by the Coordinator, shown in `GetTask`'s standing and wiped by a release. And the Stage a Task shows when its Changes differ is the lowest Change that is not through, at that Change's Stage.
