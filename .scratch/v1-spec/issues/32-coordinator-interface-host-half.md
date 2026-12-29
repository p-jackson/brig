# Coordinator interface: host half

Type: grilling
Status: resolved

## Question

Decide what the host side can ask of the Coordinator: every call the host CLI makes over the unix socket, what the board reads and does, and what the Coordinator holds to answer them. That includes the function layer beneath the gRPC handlers, which the board and the test scenario builder also call ([Engineering baseline](14-engineering-baseline.md)). Which `brig` commands and skills sit on top is [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md); this ticket fixes the calls, their fields and the stored state. The Worker's calls are [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md), and sizes, rates and statuses are [Interface limits and refusals](33-interface-limits-and-refusals.md).

What closed tickets have already put on this half:

- **Projects and Tasks.** Only the host side creates Tasks, singly or in bulk with their dependencies. A Task's fields include its Task Kind, its Repository, a Ticket identifier in one of two fixed shapes, a "part of" mark, a description that is optional when a Ticket is given, and a minimum Risk Level. A pull-request Task for a Repository off `github.com` is refused. ([Task model](06-task-model.md), [External Tickets](13-external-tickets.md), [Factory loop](07-factory-loop.md), [Worker provisioning](10-worker-provisioning.md))
- **Repositories.** A Repository records its path, kits, setup script, token command and whether its `origin` is on `github.com`. It carries Watched Paths: each has a label, and a Repository may add patterns and switch off named defaults. A pattern matches a file added, edited, deleted, or renamed from or to it. The pattern syntax is still to fix. ([Worker provisioning](10-worker-provisioning.md), [Getting work out](09-getting-work-out.md), [Sensitive Area list](19-sensitive-area-list.md))
- **Workers.** Registering a Worker returns its token and port, and removing it revokes the token. A Worker may have no Repository. The Coordinator knows when a Worker last held a Task. ([Worker provisioning](10-worker-provisioning.md), [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md), [Sandbox reuse](16-sandbox-reuse.md))
- **The loop's wait.** A host-side wait that `brig worker open --loop` blocks on until its Worker holds a Task or one is claimable for it. ([Sandbox reuse](16-sandbox-reuse.md))
- **A waiting Task.** The Operator's decisions are approve, send back, reject and release. Approve exists only on the board, covers exactly the commits the Verdict named, and answers whether a Session is listening for the decision. ([Getting work out](09-getting-work-out.md), [Board](11-board.md), [Telling the Operator](25-telling-the-operator.md))
- **Refs and review worktrees.** The hidden refs the Coordinator fetches into a Repository's registered checkout, the review worktrees made from them, and when both are deleted. ([Getting work out](09-getting-work-out.md))
- **Follow-ups.** Creating a Task from a Follow-up and recording which one came of it, and marking a Follow-up as dealt with and undoing that. ([Board](11-board.md))
- **What the board follows.** A stream of changes, a count of refused requests, and the state of the Alert command. A refused token repeats once per batch and a refused metrics export once a minute, so recorded refusals want folding. ([Board](11-board.md), [Telling the Operator](25-telling-the-operator.md), [Usage export trial](30-usage-export-trial.md))
- **Alerts and silence.** The Coordinator records each Alert it sent with the episode it belongs to. Silence is counted from the later of the last check-in, the moment a Task stopped waiting for the Operator, the Coordinator's start and the machine's wake, and a Worker whose Task waits for the Operator is never silent. ([Telling the Operator](25-telling-the-operator.md))
- **Usage.** The Coordinator holds a row for each request and a count of dropped rows that the board reads. The host half reads a Task's Usage by Stage, where a request belongs to the Stage whose report next follows it, and every row with its Task, Stage, Change and round worked out. The Coordinator's own record of when it was running is the only thing that can explain a gap in Usage. ([Usage accounting](29-usage-accounting.md), [Usage export trial](30-usage-export-trial.md))
- **From the Worker half.** ([Coordinator interface: Worker half](31-coordinator-interface-worker-half.md))
  - **Stored state.** Every accepted Move with its time, values and Attachment ids; every `Declare`; every stuck reason with its time; each Claim with the `brig-worker` version and kit hash; each Worker's last check-in; and for each Change its key, base, head, diff fingerprint and Watched Path matches.
  - **Causes outlive their Change.** A Sensitive Area or Judgement Call declared on a Change that a revised split dropped stays on the Task.
  - **A sixth Stage, open**, for a pull-request Task, from an accepted "open" Verdict or an approval to the `Opened` Move.
  - **Open: approve on a stack that did not get through.** A "review first" Verdict may leave a Change not through and the Changes above it unbuilt, naming no commit for them. Whether approve is offered then is this ticket's.
  - **Guidance to a stuck Worker**, if the host CLI keeps it, is a host-side Attachment. Adding any Attachment to a Task wakes its Worker's `Wait`.
  - **A Session is listening** while a `Wait` call is held for the Task.
  - **The Watched Path pattern syntax** was not fixed in the Worker half and is still to fix here.

## Answer

Settled with the Operator over two rounds; the rounds are in the comments below. Terms added to `GLOSSARY.md`: Blocked, Stuck, Silent. No new ADR: [approve exists only on the board](../../../docs/adr/0003-approve-only-on-the-board.md) gained one consequence, about how a board session starts.

### One layer, three doors

- **The functions in `brig-coordinator` are the interface.** The board, the socket's gRPC handlers and the test scenario builder all call the same ones.
- **The socket offers every function except three**, which only the board calls: approve, mark refusals seen, and redeeming a board link.
- **Every call on the socket is unary**, like the Worker half. Nothing streams.

### The calls

Thirty-six calls on the unix socket. The names are working names; the `.proto` files fix them.

| Group | Calls |
|---|---|
| Projects | `CreateProject`, `RenameProject`, `ListProjects` |
| Repositories | `AddRepository`, `EditRepository`, `RemoveRepository`, `ListRepositories`, `CheckRepository` |
| Workers | `RegisterWorker`, `ConfirmWorker`, `RemoveWorker`, `ListWorkers`, `HoldPane` |
| Tasks | `AddTasks`, `EditTask`, `CancelTask`, `ReleaseTask`, `ListTasks`, `GetTask`, `GetAttachment`, `AddGuidance`, `GetHistory` |
| Decisions | `SendBack`, `Reject` |
| Review | `OpenReview`, `ListLeftovers`, `DeleteLeftover` |
| Follow-ups | `ListFollowUps`, `MarkFollowUp` |
| Usage | `GetTaskUsage`, `ListUsage` |
| Refusals | `ListRefusals` |
| Coordinator | `GetStatus`, `TestAlert`, `OpenBoard`, `EndBoardSessions` |

### Nothing is deleted

Nothing is ever deleted from the record in v1.

- **Project.** Created by its own call, so a mistyped name in `brig task add` is refused and not made into a new Project. It can be renamed. There is no archive: a Project with nothing in progress shows no kanban.
- **Repository.** Every registered field can be edited later. It can be removed only when no Worker is made for it and no unfinished Task names it. It is then hidden and its name is free again.
- **Worker.** Removal keeps its record, so Usage and old Claims still name it. Its name is free again for `brig worker recreate`.
- **Task.** Cancelled, never deleted.

### Repositories and Watched Paths

- **`CheckRepository`** runs the clean check and reads `origin`, so the rule lives in one place. `AddRepository` runs it, and `brig worker add` calls it before each Sandbox.
- **The Coordinator works out for itself** whether `origin` is on `github.com`, and stores the owner and name it checks pull request URLs against.
- **Pattern syntax: anchored globs.** This settles what [Sensitive Area list](19-sensitive-area-list.md) left open.
  - A pattern is matched against the whole path from the Repository's root. `Jenkinsfile` is the root file only.
  - `*` and `?` stay inside one path segment. `**` crosses directories, and `**/` also matches none.
  - `[CS]` is a character class. Case matters.
  - No negation, no braces and no escapes.
- **Renames are read as a delete plus an add**, which is what makes "renamed from or to" hold.
- **An edit takes effect at the next implement Move.** Matches already recorded on a Change stay, and switching a default off does not clear one. A pattern added after a Change was implemented does not reach back.
- **A default is named by its pattern text** when it is switched off for a Repository.
- **Built on `globset`**, with a check of our own in front that refuses a pattern containing `{`, `}` or `\`. It is compiled only through the route that returns an error.
- **Two known misses, accepted.**
  - `dir/**` does not match the bare path `dir`, which is how a submodule at that path appears in a diff. A submodule added there is still caught, because `.gitmodules` is a default Watched Path.
  - `?` and a character class match one byte, so they miss a non-ASCII character.

### Workers

- **A Worker starts as pending.** `RegisterWorker` returns the token and port and makes the Worker pending. A pending Worker answers only `Hello`, is never handed a Task and is not shown as free.
- **`ConfirmWorker`** makes it live. `brig worker add` calls it after the self-check passes.
- **A pending Worker left behind** by a killed `brig worker add` shows in `brig worker list` as unfinished, and `brig worker remove` clears it.
- **`RemoveWorker`** revokes the token, closes the port and releases any Claim in one act. It refuses a Worker that holds a Task unless forced.
- **`ListWorkers`** gives for each Worker: its Repository, its Task, its `brig-worker` version and kit hash, its last check-in, whether it is silent, how long it has been idle, its pane standing, and whether a `Wait` is held.

### The pane lock and the loop's wait

- **The lock is a call held on the Coordinator.** `brig worker open` holds `HoldPane` for as long as it runs, with or without `--loop`. This replaces the lock in [Provisioning leftovers](26-provisioning-leftovers.md).
- **A second holder for the same Worker is refused.**
- **The same call is the loop's wait.** It returns when the Worker's standing changes: nothing to do, a Task claimable for it, holding a Task, or removed.
- **Pane standing.** The board and `brig worker list` say for each Worker: no pane, pane open, or looping.
- **`brig worker open` needs the Coordinator to be running**, which a Session needs anyway.

### Tasks

- **`AddTasks` adds one or many, all or nothing.**
  - Each new Task carries a key that lasts only for the call, so Tasks in one batch can depend on each other. A new Task may also depend on existing Tasks by id.
  - Any refusal (a cycle, an unknown Repository, a bad Ticket shape, a pull-request Task for a Repository off `github.com`) adds none and names the entry.
  - An entry may name the Follow-up it comes from. That marks the Follow-up dealt with and records the Task, in the same act.
- **A Task's id** is one global number (`brig review 41`).
- **Priority** is low, normal or high; normal by default.
- **Editing.** Every host-written field of an unclaimed Task can be edited, dependencies included, except its Project and its Task Kind. A claimed, complete or cancelled Task is frozen whole. To change a claimed Task the host side releases it first.
- **`AddGuidance`** adds a host-written Attachment labelled `guidance` to any Task that has not ended. A waiting Worker's `Wait` returns, and an unclaimed Task carries the note to whoever claims it. Feedback stays inside `SendBack`. Whether a `brig` command exposes it is [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md)'s.

### A Task's state

Six states, with two marks.

| State | Meaning |
|---|---|
| blocked | Unclaimed, with a dependency that is not complete. It says so when that dependency is cancelled. |
| ready | Unclaimed and claimable |
| claimed | A Worker holds it. Shown with its Stage: plan, implement, checks, Self-review, Verdict, open, or investigate. |
| waiting for review | A "review first" Verdict has no Decision yet |
| complete | Pull requests reported, or report handed in |
| cancelled | Shown as "rejected" when a Decision ended it |

- **Stuck is a mark on a claimed Task**, not a state, because a Worker can be stuck in any Stage, the open Stage included.
- **Silent is a mark on the Worker**, shown on its Task.
- **"Approved, not yet opened"** is the claimed state in the open Stage with an approval behind it.
- **Cancel and reject are final**, like complete. Each takes an optional short reason, kept on the record.

### Releasing a Task

- **A release wipes the slate.** The "sent back before" mark and the causes kept from dropped Changes belong to the Claim and go with it.
- **The new Claim starts at plan** and reads the old Attachments, feedback included.
- **The old Claim's Moves, Changes and Decisions stay as history.**
- **A Worker cannot cause a release**, so it cannot shed a cause this way.

### Decisions

- **Each Decision names the Verdict it answers**, so a page left open cannot decide a newer Verdict.
- **All three answer whether a Session is listening.**
- **`SendBack` needs feedback text**, which becomes a host Attachment labelled feedback.
- **Approve records the commits it covers.**
- **When approve is offered.** This settles what [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md) passed on.
  - Offered when every Change in the Verdict has a commit, even if one is not through. The board names what did not pass beside the button, and the Operator makes the final call.
  - Not offered when any Change is unbuilt, because the Task would complete with part of its work never done. The Operator sends back or rejects. A send-back may say to drop the unbuilt Changes, which brings a new Verdict that can be approved.

### Review worktrees and leftovers

- **One worktree for each Task**, at the head of its topmost built Change, under `~/.local/share/brig/review/<task>`. This amends [Getting work out](09-getting-work-out.md), which put it beside the registered checkout.
- **The Coordinator makes and deletes worktrees.**
- **`OpenReview` answers** with the path and each Change's key, base and head, so `git diff <base>..<head>` shows one Change alone. The hidden refs are readable from inside the worktree.
- **Running it again** moves the worktree to the newest reported commits, unless the Operator edited it. An edited one is left alone and the answer says so.
- **A worktree the Operator edited outlives its Task** and is listed by `ListLeftovers`, with the kept prototype commits.
- **`DeleteLeftover`** removes a kept worktree or a kept prototype commit.

### Follow-ups

- **`ListFollowUps`** lists them across Tasks, with the mark and the Task that came of each.
- **`MarkFollowUp`** marks one as dealt with and undoes that.
- **Adding a Task from one** is an entry in `AddTasks`, on the board and on the socket alike.

### Refusals

- **Folded.** One row for each Worker and kind of refusal, with how many, the first time, the last time and the latest detail.
- **The count in every board view** is the number of rows with a refusal the Operator has not yet seen. "Mark all seen" on the Refusals view clears it.
- **The Lead can read the list and cannot mark it seen.**
- How a refusal is recorded is still [Interface limits and refusals](33-interface-limits-and-refusals.md)'s.

### Usage

- **`GetTaskUsage`** gives a Task's Usage by Stage, as [Usage accounting](29-usage-accounting.md) set out.
- **`ListUsage` is paged**, because every call is unary and the rows have no bound.
- **The Coordinator records when it was running**: a start time, a "last alive" time written every minute, and each wake from sleep. The Usage section names any stretch inside a Stage when it was down.

### The board

- **Starting a session.** `OpenBoard` asks the Coordinator to open the Operator's browser itself, with a command from configuration (`xdg-open` by default, `open` on macOS). It answers only "opened", so the one-time link never crosses the socket.
  - The link works once and for 60 seconds.
  - A session is stored hashed, survives a Coordinator restart, and lasts 30 days from its last use.
  - `EndBoardSessions` ends every board session.
  - This is not proof against a Lead that edits the database file, since it runs as the Operator. It removes the easy route.
  - `brig board` therefore cannot work over SSH or on a machine with no browser.
- **What the board follows.** A feed inside the process says which Task, Worker or view changed, and the board then reads again through the same functions.
- **The two-week fold.** In the All Tasks view a Task that ended more than two weeks ago sits in a folded area at the bottom of its Project, closed by default and headed with how many it holds.
  - "Ended" covers complete and cancelled alike, counted from the moment the Task ended.
  - A Project's ready, blocked and complete counts still count every Task.
  - The two weeks is a setting. Nothing is stored for it, so `ListTasks` takes the same cut as a filter.
- **`GetStatus`** gives the version and commit, the protocol version, how long the Coordinator has been up, whether the Alert command last worked, and the counts every board view shows.

### The record of host-side changes

- **Every host-side change is recorded with its time and its door**, board or socket. The socket cannot tell the Operator from the Lead.
- **What is recorded:** Tasks added, edited, cancelled and released, every Decision, Workers and Repositories added and removed, Watched Paths changed, and Follow-ups marked.
- **`GetHistory`** reads it, and a Task's panel shows its own history from it. Nothing is pruned in v1.

### What the Coordinator holds for this half

Beside what the Worker half writes down.

- Projects: a name.
- Repositories: name, path, kits, setup script, token command, the `github.com` owner and name or none, its own Watched Paths with their labels, the defaults switched off, and whether it was removed.
- Workers: name, Repository, token hash, port, `brig-worker` version, kit hash, whether pending, live or removed, and when it last held a Task.
- Tasks: the host-written fields, dependencies, state, and when and how it ended.
- Decisions, each with the Verdict it answers, its door, and for an approval the commits.
- Host-written Attachments, and the mark beside each Follow-up with the Task that came of it.
- Review worktrees and kept prototype commits.
- Board sessions, hashed, with their last use.
- The record of host-side changes.
- When the Coordinator was running, and each wake.
- Which refusal rows the Operator has seen.

### Facts found during this ticket

Run against `globset` 0.4.22, `glob` 0.3.4, `wax` 0.7.0, `ignore` 0.4.35 and git 2.56.1 on this machine, and read from [blessed.rs](https://blessed.rs/crates), [globset's documentation](https://docs.rs/globset/0.4.22/globset/) and [git's glossary](https://git-scm.com/docs/gitglossary).

- **`globset` is the only globbing crate blessed.rs lists.** With `literal_separator(true)` a pattern is anchored to the whole path, `**/Dockerfile*` matches at the root and at any depth, and case matters. A 1 MB hostile path matched in 1.6 ms. It is pure and accepts paths that are not valid UTF-8.
- **Where `globset` differs from the syntax chosen.** Braces and backslash escapes are always on. `dir/**` does not match the bare path `dir`. `?` and classes match one byte. `Glob::compile_matcher()` panics on an oversized pattern, where `GlobSetBuilder::build()` returns an error.
- **Its footprint** is six crates: `aho-corasick`, `bstr`, `log`, `memchr`, `regex-automata`, `regex-syntax`.
- **The `glob` crate** has no dependencies and no braces or escapes, and matched `globset` on every default pattern. It never matches a path that is not valid UTF-8, and no bound on its matching time is stated.
- **gitignore matching (`ignore`)** puts `**/` in front of a pattern with no slash, so `Jenkinsfile`, `LICEN[CS]E*` and `.yarnrc*` would match at any depth.
- **`xdg-open` is installed on this machine** and a handler for `http` is registered. No link was opened.

### Details filled in while writing this up

Not put to the Operator as questions.

- A Repository's path cannot be edited while one of its Tasks is claimed, because the hidden refs live in that checkout.
- A pending Worker's name is taken, like a live one's.
- Releasing a Task in the open Stage drops its approval with the rest of the Claim.
- A `HoldPane` call that drops reads as "no pane" at once.
- When a Worker is removed while its pane is held, `HoldPane` returns "removed".
- A Project's name is unique.

### Considered and dropped

- **`brig board` printing the one-time link.** A steered Lead could take it and post an approval.
- **Approve offered for every Verdict**, unbuilt Changes included. The Task would complete with work missing.
- **The "sent back before" mark outliving a release.** The work is redone from nothing, and only the host side can release.
- **A Project made by the first Task that names it.** A typo would make a new Project.
- **An archive for Projects.** The fold of ended Tasks covers it with nothing stored.
- **One review worktree for each Change.**
- **gitignore matching for Watched Paths.** It changes what the defaults mean.
- **The `glob` crate**, for the two reasons under the facts.
- **A lock file for `brig worker open`.** It tells the Coordinator nothing.
- **A count of every refusal since the Coordinator started.** It only grows.

### Passed to other tickets

- **[Interface limits and refusals](33-interface-limits-and-refusals.md)**: how long `HoldPane` holds and what a restart does to it; the caps on host-written text (titles, descriptions, guidance, feedback, reasons, pattern text, the number of patterns and of Tasks in one `AddTasks`); the statuses of host-side refusals; recording refusals so that they fold by Worker and kind and carry a seen mark; the page size of `ListUsage`.
- **[Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md)**: the commands on top of these calls, among them Projects, editing and removing a Repository, editing a Task, history, leftovers, status and ending board sessions; `brig board` printing no link; `brig worker add` calling `CheckRepository` and `ConfirmWorker`; `brig worker open` holding `HoldPane`; whether guidance gets a command; the fold as a filter on the Task list; the reason on cancel and reject.
- **Closed tickets amended**, each with a comment: [Task model](06-task-model.md), [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md), [Getting work out](09-getting-work-out.md), [Worker provisioning](10-worker-provisioning.md), [Board](11-board.md), [Engineering baseline](14-engineering-baseline.md), [Sandbox reuse](16-sandbox-reuse.md), [Sensitive Area list](19-sensitive-area-list.md), [Provisioning leftovers](26-provisioning-leftovers.md), [Usage accounting](29-usage-accounting.md).

## Comments

### 2026-12-29: round 1, settled with the Operator

- **Approve when a stack did not get through.** Offered when every Change in the Verdict has a commit, even if one is not through; the board names what did not pass beside the button. Not offered when any Change is unbuilt: the Operator sends back or rejects, and a send-back may say to drop the unbuilt Changes.
- **Starting a board session.** The one-time link never crosses the socket. The host call asks the Coordinator to open the Operator's browser itself with a command from configuration (`xdg-open`, or `open` on macOS) and answers only "opened". The link works once and for 60 seconds. A session is stored hashed, survives a restart and lasts 30 days from its last use. A second host call ends every board session. Not proof against a Lead that edits the database file.
- **Guidance.** One host call adds a host-written Attachment labelled `guidance` to any Task that has not ended. Feedback stays inside send-back.
- **A release wipes the slate.** The "sent back before" mark and the causes kept from dropped Changes belong to the Claim and go with it. The old Claim's Moves, Changes and Decisions stay as history. Cancel and reject are final.
- **Nothing is deleted.** A Project is created by its own call and can be renamed; there is no archive. A Repository's fields can be edited, and it can be removed only when no Worker is made for it and no unfinished Task names it. A removed Worker's record is kept and its name is free again. A Task is cancelled, never deleted. The Operator added: the views that show completed Tasks fold those older than two weeks into an area that can be opened.
- **Adding and editing Tasks.** One call adds one or many, all or nothing, with keys that last for the call so new Tasks can depend on each other. A Task's id is one global number. Priority is low, normal or high. Every host-written field of an unclaimed Task can be edited except its Project and Task Kind; a claimed, complete or cancelled Task is frozen.
- **`brig review`.** One worktree for each Task, at the head of its topmost built Change, under `~/.local/share/brig/review/<task>`. The answer lists each Change's key, base and head. Running it again moves the worktree unless the Operator edited it.
- **Watched Path patterns.** Anchored globs matched against the whole path from the Repository's root: `*` and `?` stay inside one segment, `**` crosses directories, `[CS]` is a class, case matters, and there is no negation and no braces. Renames are read as a delete plus an add. An edit takes effect at the next implement Move and does not reach back. Built on `globset` with a check of our own in front that refuses `{`, `}` and `\`, compiled only through the route that returns an error. Two known misses are accepted: `dir/**` does not match the bare path `dir`, and `?` or a class misses a non-ASCII character.
- **Refusals.** Folded to one row for each Worker and kind, with a count, first time, last time and latest detail. The count in every view is the rows with a refusal not yet seen, cleared by "Mark all seen" on the board. The Lead can read the list and cannot mark it seen.
- **The pane lock** is a call held on the Coordinator by `brig worker open`, with or without `--loop`. A second holder for the same Worker is refused. The same call is the loop's wait and returns when the Worker's standing changes. The board and `brig worker list` say for each Worker: no pane, pane open, or looping.
- **A record of host-side changes**, each with its time and its door (board or socket), never pruned in v1. A Task's panel shows its own history from it.

### 2026-12-29: round 2, settled with the Operator

- **The two-week fold.** In the All Tasks view a Task that ended more than two weeks ago, complete or cancelled, sits in a folded area at the bottom of its Project. The counts still count every Task, the two weeks is a setting, and the host CLI's list takes the same cut as a filter.
- **A Task's state** is one of blocked, ready, claimed (with its Stage), waiting for review, complete, cancelled. Stuck is a mark on a claimed Task and silent a mark on the Worker. Cancel and reject each take an optional short reason.
- **A Worker is pending** from registration until `brig worker add` confirms it after the self-check.
- **No new ADR.** The board-session choice is added to the approve ADR as a consequence.
- **The list of calls and the details that follow** were accepted as put.

### 2026-12-29: from Interface limits and refusals

From [Interface limits and refusals](33-interface-limits-and-refusals.md). The fold and the seen mark stand, with "kind" fixed as eleven kinds of Refusal and five connection events, so a Worker has at most sixteen rows. The count in every view takes boundary rows only; a refused "open" Verdict, a failed fetch and a dropped connection never count. `HoldPane` has no time limit, is answered "try again" when the Coordinator stops, and after a restart the first caller holds. Host-side refusals use the same statuses, with `NotFound` and `AlreadyExists` for names, and are not recorded. `ListUsage` pages by 1,000 rows. The caps on host-written text, and the shape of Project, Repository and Worker names, are in that ticket's table.

- **From [Spec open points](39-spec-open-points.md)**, settled on 2026-12-29. `ReleaseTask` takes an optional reason of at most 2,000 bytes, kept on the record. `ListWorkers` gives each Worker one standing: pending, port taken, or live. A release also wipes the "approval dropped" mark.
