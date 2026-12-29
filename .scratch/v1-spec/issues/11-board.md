# Board

Type: prototype
Status: resolved
Blocked by: 04, 07

## Question

What does the board show and let the Operator do, and is it a web page, a TUI, or both?

- What the Operator needs to see at a glance: which Worker holds which Task, its stage, and any Verdict with its reasons.
- How Tasks across several projects are shown.
- Whether the board is only for watching or also where the Operator acts on a Verdict.
- Which form to build first.
- How the board shows that it has lost its connection to the Coordinator, since a topcoat page keeps displaying its last state with no sign that it is stale.

Facts from [the Task model](06-task-model.md) that bear on this:

- Tasks are grouped by Project; a Project is only a name. Each Task has a Task Kind (pull request or report), and only pull-request Tasks have a Verdict.
- "Waiting for the Operator" has two ways in: a "review first" Verdict, or a stuck Worker with a reason. The Operator's decisions are approve, send back with feedback, reject, and (for a stuck Worker) release.
- Claims never expire, so the board is where a silent Worker is noticed and released.
- The Coordinator does not know whether a pull request has merged.
- Attachments (plans, reviews, reports, feedback) are the documents to show for a Task.

Facts from [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) that bear on this:

- Approve exists only on the board; the host CLI has no approve command ([ADR](../../../docs/adr/0003-approve-only-on-the-board.md)). So the board is not only for watching, which settles that bullet above. Send back, reject, guidance and release are also in the host CLI.
- The board needs a session that only `brig` on the host can start (a one-time link), checks the `Host` and `Origin` headers, and changes nothing on a GET.
- Worker-written text is rendered as markdown with raw HTML escaped, links shown as plain text with their full URL, and images loaded over `https` only. Every Attachment shows who wrote it: which Worker, or the host side.
- Every request the Coordinator refuses from a Worker (bad token, wrong port, over a limit) is recorded and must be shown to the Operator.
- Removing a Worker revokes its token and releases its claim in one act.

Facts from [Factory loop](07-factory-loop.md) that bear on this:

- A pull-request Task has one Change or a stack of them. Stages are plan, then per Change implement, checks and Self-review (up to three rounds), then one Verdict. A report Task has plan, investigate, report.
- Each Stage move carries a small structured value (Risk Level and Sensitive Areas per Change, commit id, checks result, each reviewer's pass or changes with its round, the Verdict and its causes) and a labelled Attachment that opens with a short summary. That, plus the last check-in, is all the board has for a Task in progress; the live detail is the Worker's pane.
- The Verdict names which Changes the Operator needs to read, so a stack with one risky Change should lead the Operator to that Change.
- Checks and Self-review results are the Worker's own account and should be shown as such ([ADR](../../../docs/adr/0004-checks-and-self-review-run-inside-the-worker.md)).
- **A follow-ups view is required.** Workers hand in suggested follow-ups as a labelled Attachment. The Operator wants one place that shows all of them across Tasks, because they may never open a Task whose pull request opened unattended.

Facts from [External Tickets](13-external-tickets.md) that bear on this:

- A Task may carry a Ticket identifier, `ENG-123` (Linear) or `owner/repo#12` (GitHub), and a "part of" mark. Several Tasks may share one Ticket.
- A GitHub identifier is enough to build a link. A Linear link needs the Operator's workspace name (`https://linear.app/<workspace>/issue/ENG-123`), which Brig does not hold anywhere yet.
- A Task with a Ticket may have no description: the Ticket's text is not stored, so the board has the title, the identifier and the Worker's plan to show.

Facts from [Worker provisioning](10-worker-provisioning.md) that bear on this:

- The Coordinator knows each Worker's name, Repository (or none), Task and protocol version. It does not track whether the Worker's Sandbox is running or even exists: the host CLI asks sbx, in `brig worker list`. Adding and removing Workers happens in the host CLI, not on the board.

Facts from [Getting work out](09-getting-work-out.md) that bear on this:

- The Operator reads a waiting change with their own tools, in a worktree that `brig review <task>` creates on the host from commits the Coordinator fetched. The board is not asked to be the diff viewer; whether it shows more than the Verdict's reasons, the Changes and files to read, and a summary of what changed is this ticket's to decide.
- The Coordinator refuses a Verdict of "open the pull request" for causes it can see: the Task was sent back before, the Worker's own values name a cause (a Risk Level of high, a Sensitive Area), or a Change touches a path that matches a path rule. The board should say which cause forced the review, and for a path match which rule and which files.
- An approval covers exactly the commit ids the Verdict named, so the board can show what the Operator is approving.
- Approve tells the Worker to open the pull requests; the Worker does the pushing. A Task that is approved while its Worker is not checking in is "approved, not yet opened" until a session in that Sandbox picks it up.
- A pull request opened unattended is a draft; one the Operator approved opens ready for review. Reported pull requests are the Worker's claim, checked for shape only.
- "Operator reviews first" is not enforced against a Worker that ignores it ([ADR](../../../docs/adr/0007-workers-push-and-open-their-own-pull-requests.md)), so the board must not present a waiting Task as proof that nothing has been pushed.
- A report Task may leave one prototype commit kept on the host until the host side deletes it, and review worktrees the Operator has edited are kept and listed. Both are things the board could show.

Facts from [Sandbox reuse](16-sandbox-reuse.md) that bear on this:

- Brig never removes or stops an idle Worker, so the board is asked to show which Workers are idle and for how long.
- With `brig worker open --loop` a Worker with no Task runs no Session: a host-side `brig` process waits on the Coordinator and the Sandbox is stopped. The Coordinator can tell a Worker whose loop is waiting from one with no pane at all, and the board could show the difference.
- A released Task may be claimed again by the Worker that held it. A rejected, cancelled or released Task's work stays in that Worker's clone only until its next Task starts.

## Answer

Settled with the Operator over two rounds of prototype. Prototypes, throwaway and with made-up Tasks: [round 1](../prototypes/board/round-1.html) (three layouts, none chosen) and [round 2](../prototypes/board/round-2.html) (the one agreed, with `?variant=side`). They are the reference for how the board looks; this answer says what it does. Term added to `GLOSSARY.md`: Follow-up. No ADR.

### Form

- **A web page, and only that in v1.** No TUI. Approve already needs the board's own session, and the host CLI covers the other decisions.
- **A kanban, a list, and a panel.** Four views across the top (In progress, All Tasks, Follow-ups, Refusals and leftovers), with a fixed panel on the right, about 40% of the width, that is always there. How many Tasks wait for the Operator, and which Workers are free, show in every view.

### In progress

- **One kanban per Project, stacked**, all sharing the same columns: Plan, Implement, Checks and Self-review, Waiting for you, Opening. Checks and Self-review share a column because a Change goes round between them. A report Task's investigate Stage sits under Implement.
- **Waiting for you** holds both a "review first" Verdict and a stuck Worker, told apart on the card. **Opening** holds an approved Task until its pull requests are reported, which is where "approved, not yet opened" shows.
- **A card** shows the title, the Change and round, which checks and reviews passed, its Worker, its Ticket identifier, why it waits, and which Tasks it holds up. For a waiting or approved Task the review marks cover every Change, and one that did not pass wins.
- Each Project says how many of its Tasks are ready, blocked and complete, which leads to the list.

### All Tasks

- Every Task, grouped by Project and indented by dependency, with its state in words. Filters: waiting for you, in progress, ready, blocked, complete.

### The panel

- **Overview of the picked Task.** For a Verdict: the decision buttons, `brig review <task>` with a copy button, and why it came to the Operator, saying for each cause whether the Worker said it or the Coordinator found it. Then a table of Changes with Risk Level, commit, size, the files to read, and each check's and review's latest result and round. Then the Attachments.
- **Attachments read as documents.** They are grouped into the whole Task and each Change, each with its label, first summary line and result. Opening one replaces the overview, with Previous, Next and a way back. A result in the table of Changes opens its document. Results from earlier rounds stay in the list, dimmed. Every document says who wrote it.
- The board is not a diff viewer.

### Acting on a Task

- **Approve, send back, reject**, for a Verdict. Approve names the commits it covers. Send back has a text box, because the feedback has to be recorded.
- **No guidance from the board.** A stuck Task shows the Worker's question and which Worker's pane to answer it in; the Worker resumes by itself. The Operator would rather talk to the agent directly.
- **Release**, for a stuck or silent Worker, after a warning that unpushed work is lost.

### Follow-ups

- **One place for all of them**, across Tasks, each handled on its own. So a Worker hands in each Follow-up as its own Attachment, not as one list. That gives the Coordinator something to mark without reading any text.
- **Add as Task** opens a form filled with the text, the Project and the Repository of the Task it came from. The Operator writes the title and picks the Task Kind and priority. Adding it marks the Follow-up as dealt with and records which Task came of it. The form says that the Worker's words become the Operator's once added, because every Worker on the Project may read a Task's description.
- **Copy** gives the text with the Task and pull requests it came from, for pasting into Linear's bot or elsewhere. It marks nothing.
- **Dealt with** is a mark for anything handled elsewhere. It moves the Follow-up to a folded list and can be undone. The Coordinator stores the mark beside the Attachment, which itself never changes, and does nothing else with it.

### Links

- **Tickets.** A GitHub identifier links to its issue. A Linear one links only if the Operator has set their workspace name, an optional setting; without it the identifier is plain text.
- **Pull requests** are links. The Coordinator has already checked that the address is in the Task's Repository.
- Links inside Worker-written text stay plain text, as Trust boundary and Worker auth decided.

### Silence, refusals and a lost connection

- **Silent** means no check-in for 15 minutes, a setting. It is shown on the card and in the panel and raises no alert there.
- **Refusals and leftovers** lists requests refused from Workers, review worktrees kept because the Operator edited them, and kept prototype commits.
- **Lost connection.** A red banner gives the time of the last known state, the board turns grey, and every button that changes something is disabled.

### Details that follow

Not put to the Operator one by one.

- The board can now create Tasks, which so far only the host CLI could. The Operator is the only one with a board session, so "only the host side creates Tasks" still holds.
- Because pages are server-rendered, noticing the lost connection needs a small script in the page. topcoat gives no sign of it.
- "Dealt with" for a Follow-up the Lead turns into a Task has to be reachable from the host CLI too.

### Considered and dropped

- An inbox of decisions, one lane per Worker, and a single table of Tasks by Project (round 1's three layouts).
- A fly-out, which covers the Waiting for you column, and a panel that appears only when a Task is picked.
- A Coordinator that copies Follow-ups to a tracker: Brig writes nothing back ([External Tickets](13-external-tickets.md)).

### Passed to other tickets

- **[Telling the Operator](25-telling-the-operator.md)** (new): now that the board and herdr are both decided.
- **[Engineering baseline](14-engineering-baseline.md)**: the script that notices a lost connection, and two settings.
- **[Factory loop](07-factory-loop.md)** (resolved, comment added): one Attachment per Follow-up.
- **The Coordinator's interface** and **the host CLI and the Lead's skills** (map, not yet specified): see there.

## Comments

### 2026-12-28: prototype ready for the Operator

[Three layouts of a web board](../prototypes/board/round-1.html), throwaway, with made-up Tasks: `?variant=A` (Inbox), `B` (Workers), `C` (Projects). The bar at the bottom also simulates a lost connection and a quiet day. Waiting for the Operator's reaction; nothing is decided yet.

### 2026-12-28: round 1 reaction, and round 2

The Operator liked none of the round 1 layouts as a whole. Kept from it: grouping by Project (C), seeing which reviews passed, and the copyable `brig review` command. Dropped: sending guidance to a stuck Worker from the board, because the Operator would talk to it in its herdr pane. Asked for: a kanban of what is in progress, stacked by Project; a separate list of every Task showing ready, blocked and so on; and Attachments that can be clicked through like documents, in a fly-out or a fixed panel of about 40%.

[Round 2](../prototypes/board/round-2.html) shows that, with three panel behaviours (`?variant=push`, `fly`, `side`). Waiting for the Operator's reaction.

### 2026-12-28: round 2 reaction

- **Panel:** the fixed one, always on the right at about 40%.
- **Send back** keeps its text box on the board.
- **Follow-ups:** "Dealt with" stays, for things handled elsewhere. The Operator often deals with one by adding it as a Task, or by pasting it into Linear's bot, and asked for buttons for both.
- **Ticket links** were not in the prototype, so they could not be judged.

Added to round 2 for the Operator to react to: "Add as Task" (a form filled from the follow-up), "Copy", follow-ups handled one at a time, and Ticket and pull request links.

### 2026-12-28: agreed

The Operator agreed to round 2 as it stands, including the Follow-up buttons, Tasks created from the board, and one Attachment per Follow-up.

### 2026-12-28: from Sensitive Area list

From [Sensitive Area list](19-sensitive-area-list.md). A Verdict's causes gain the **Judgement Call**, said by the Worker: the overview should show its kind (product or design), what was chosen and what was rejected. "Path rule" is now **Watched Path**; each carries a label (the Sensitive Area a default backs up, or the Operator's own words), which is the "why" to show beside the pattern and files.

### 2026-12-28: from Engineering baseline

From [Engineering baseline](14-engineering-baseline.md), after a probe of Topcoat 0.12.1 ([../prototypes/topcoat-probe/](../prototypes/topcoat-probe/)). The board as designed runs under a content security policy with no inline scripts and no eval, provided it keeps four rules. It uses live regions only, with no streamed responses, runtime expressions or inline event handlers. The live endpoint has a fixed path, or a tab left open across an upgrade stays stale for good. The policy header is attached by the layer that also covers the router's own error pages. The lost-connection banner comes from a small script that wraps `WebSocket` before Topcoat's runtime loads, because the runtime exposes nothing to observe; it reconnects by itself at 1, 3, 7 and 15 seconds. A live update reached the page in about 40 ms.

### 2026-12-28: from Telling the Operator

From [Telling the Operator](25-telling-the-operator.md). Four additions to the board. Refused requests show as a count in every view, because only a failed token check raises an Alert. A failing or missing Alert command shows as a line on the board. Approving a Task whose Worker has no Session listening says so at that moment and shows `brig worker open <worker>`. And silence changes slightly: no Worker counts as silent until 15 minutes after the Coordinator started or the machine woke, a Worker whose Task waits for the Operator never counts, and silence is counted from the later of the last check-in and the moment the Task stopped waiting.

### 2026-12-28: from Usage accounting

From [Usage accounting](29-usage-accounting.md). The panel's overview gains a Usage section. It has one row for each Stage with its Change, then two buckets (waiting for the Operator, and no report followed) and a total. Usage a Worker sent while it held no Task belongs to no Task, so the board never shows it; it is in the host CLI's CSV. Each row gives the number of requests, the four token counts, a list-price estimate, and the model and effort that ran, with a line for each review by name under Self-review. It updates as rows arrive, and a Task in progress with no row yet says so. It says in words that the figures are the Worker's own, that the estimate is not a charge, and that the Lead's and the Operator's own sessions are not counted. No figure goes on a card or in the All Tasks list, and there is no view across Tasks in v1. Exports dropped or refused join Refusals and leftovers.

### 2026-12-29: from Usage export trial

From [Usage export trial](30-usage-export-trial.md). Usage has gaps the Worker's side never shows: every export refused, and everything sent while the Coordinator was down and until the exporter reconnected (43 seconds after a 10-minute outage), is lost and never sent again. A Usage section can only explain such a gap from the Coordinator's own record of when it was running. The Refusals view will see the same refusal many times: a stale token gives one per batch, up to one every 5 seconds, and a Worker that switches the metrics exporter on gives one a minute.

### 2026-12-29: from Coordinator interface: Worker half

From [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md). Eight things the board will meet. The Opening column is now a Stage, open. The Coordinator finds one more cause itself, "a Change is not through". A cause may belong to a Change that a revised split has since dropped. A Verdict may leave the Changes above a failing one unbuilt, so the table of Changes has rows with no commit. Rounds are the Coordinator's own numbering and start again after a send-back. The interface review has a third result, "could not run". Every stuck reason is kept with its time, not only the latest. And "a Session is listening" means a `Wait` call is held.

### 2026-12-29: from Coordinator interface: host half

From [Coordinator interface: host half](32-coordinator-interface-host-half.md). Eight things for the board. In All Tasks, a Task that ended more than two weeks ago, complete or cancelled, sits in a folded area at the bottom of its Project, closed by default; the counts still count every Task and the two weeks is a setting. A Task's state is one of six (blocked, ready, claimed with its Stage, waiting for review, complete, cancelled), with stuck as a mark on a claimed Task and "rejected" shown for a Task a Decision ended. Approve is offered when every Change in the Verdict has a commit, with what did not pass named beside the button, and is not offered when a Change is unbuilt. Refusals are folded to one row for each Worker and kind, the count in every view is the rows not yet seen, and the Refusals view has "Mark all seen". Each Worker shows whether it has no pane, an open pane, or a loop. The panel shows a Task's history of host-side changes, each with its door. The Usage section names any stretch when the Coordinator was down. A session starts when the Coordinator opens the browser itself, lasts 30 days from its last use and survives a restart.

### 2026-12-29: from Interface limits and refusals

From [Interface limits and refusals](33-interface-limits-and-refusals.md). The count of refused requests in every view is the number of boundary rows with a Refusal the Operator has not yet seen: identity, unknown call, rate, version, size, malformed, not allowed and count. Loop rows (out of order, try again), connection events and the Coordinator's own errors show in the Refusals view and never count. A Worker has at most sixteen rows, each with a count, first time, last time and latest detail, and nothing about Refusals goes on a Task's panel. A Worker whose stored port is taken when the Coordinator starts shows as "port taken", with the port number.

- **From [Spec open points](39-spec-open-points.md)**, settled on 2026-12-29. The Verdict Stage has no column: a Task in it sits under Checks and Self-review with a card that reads "Verdict". A Task whose Changes differ shows the lowest Change that is not through, at that Change's Stage; one just sent back shows implement with a "sent back" mark. Release has an optional box for a reason. A tenth cause exists, "an approval was dropped", stated by the Coordinator.
