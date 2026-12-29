# Brig

A single-user, local system in which one person hands software tasks to untrusted, sandboxed coding agents and stays in control of what leaves the machine.

## Language

### People and agents

**Operator**:
The human who owns the machine, decides how many **Workers** exist, and makes the final call on every **Verdict**.
_Avoid_: User, admin, human

**Lead**:
The trusted agent on the **Operator**'s machine that plans work with the **Operator** and adds and manages **Tasks** in the **Coordinator** at the **Operator**'s direction. It leaves **Workers** and **Repositories** to the **Operator**.
_Avoid_: Main agent, coordinator agent, orchestrator

**Worker**:
An untrusted agent that runs inside a **Sandbox** and carries one claimed **Task** at a time through to its completion.
_Avoid_: Remote agent, sub-agent, factory

### System

**Brig**:
The system as a whole: the **Coordinator** together with everything the **Operator**, the **Lead** and the **Workers** use to reach it. It never means a single **Sandbox**, and it never means the **Coordinator** alone.
_Avoid_: Orchestrator, factory

**Coordinator**:
The deterministic service on the **Operator**'s machine that holds every **Task** and enforces who may change it. It is not an agent and makes no judgement calls.
_Avoid_: Orchestrator, server, coordinator agent, Brig

**Sandbox**:
The isolated environment a single **Worker** runs in.
_Avoid_: Container, VM, worktree, brig, cell

**Session**:
One run of Claude Code inside a **Worker**'s **Sandbox**, from its start to its exit. A **Worker** has many over its life. A **Session** begins knowing nothing of the ones before it, takes at most one newly claimed **Task**, and may instead carry on the **Task** its **Worker** already holds.
_Avoid_: Run, conversation, context

**Host side**:
The trusted part of **Brig**: the **Operator**, the **Lead** and the **Coordinator**, all on the **Operator**'s machine and outside every **Sandbox**. A **Worker** is never part of it.
_Avoid_: Host, trusted side, control plane

### Work

**Project**:
A named body of work that groups **Tasks**. Every **Task** belongs to exactly one. A **Project** is not a repository: one repository may host several **Projects**.
_Avoid_: Repo, workspace

**Task**:
A unit of work held by the **Coordinator**, which a **Worker** claims. It belongs to one **Project** and has one **Task Kind**.
_Avoid_: Ticket, issue, job

**Claim**:
A **Worker**'s hold on a **Task**, from the moment the **Coordinator** hands the **Task** over until it completes, is cancelled or is released. A **Task** that is released and taken again is under a new **Claim**.
_Avoid_: Lease, lock, assignment

**Repository**:
A git repository the host side has registered with the **Coordinator** under a short name. A **Task** may name the one it must be worked in. A **Worker** is made for one **Repository** or for none, and that never changes.
_Avoid_: Project, workspace, checkout

**Task Kind**:
What a **Task** is expected to produce, chosen from a fixed list. The kind decides how the **Task** completes. The kinds are **pull request** and **report**.
_Avoid_: Task type, output type

**Attachment**:
A text document added to a **Task** by the **Worker** that has claimed it or by the host side. Once added it is never changed or removed, and it never changes the state of the **Task**. Each carries a label that says what kind of document it is, such as a plan, a report or a **Follow-up**.
_Avoid_: Note, comment, artifact

**Follow-up**:
A suggestion for further work that a **Worker** noticed while on a **Task**, handed in as an **Attachment** of its own. It becomes a **Task** only when the **Operator** decides so, and can be marked as dealt with.
_Avoid_: Task, to-do, suggestion

**Guidance**:
A host-written **Attachment** that tells a **Task**'s **Worker** something outside a **Decision**. It changes nothing about the **Task**. The text that comes with a send-back is feedback, not **Guidance**.
_Avoid_: Feedback, hint, instruction

**Stage**:
A named step in a **Worker**'s progress through a claimed **Task**. Each **Task Kind** has its own fixed sequence of **Stages**, and the **Coordinator** refuses a move that skips one.
_Avoid_: Step, phase, status

**Move**:
A **Worker**'s statement to the **Coordinator** that a **Stage** of its **Task** has ended, carrying that **Stage**'s values and naming its **Attachments**. The **Coordinator** accepts or refuses it.
_Avoid_: Stage report, report, transition

**Change**:
The part of a **Task**'s work that becomes one pull request. A **Task** whose **Task Kind** is pull request has one **Change**, or several in an order where each is built on the one before. Always written with a capital.
_Avoid_: Layer, slice, diff, patch

**Risk Level**:
How much could go wrong with a **Change**: low, medium or high. The **Worker** assesses it before it implements anything and may afterwards raise it but never lower it. The host side may set a minimum for every **Change** of a **Task** when it creates the **Task**.
_Avoid_: Priority, severity

**Sensitive Area**:
A kind of code or configuration where a mistake is costly or hard to spot, such as access control or deployment. The **Worker** judges from what a **Change** does whether it touches one, and a **Change** that does gets a "review first" **Verdict** however good its **Self-review** was. Touching one says nothing about the **Change**'s **Risk Level**.
_Avoid_: Risky area, protected path, escalation category

**Watched Path**:
A file path pattern held by the **Coordinator**. When a **Change** touches a matching file, the **Coordinator** accepts no **Verdict** on its **Task** but "review first", whatever the **Worker** reported. It watches and does not protect: it catches a **Worker**'s misjudgement, not a **Worker** that ignores the **Coordinator**.
_Avoid_: Path rule, protected path, guarded path

**Judgement Call**:
A choice a **Worker** made in a **Change** that nothing had settled for it, that had a real alternative, and that later work will have to live with. It is one of two kinds: product, a behaviour users will notice, or design, a structure or format the repository did not have before. A **Change** with a **Judgement Call** gets a "review first" **Verdict** and no extra **Self-review**.
_Avoid_: Decision, assumption, product decision, escalation

**Self-review**:
A **Worker**'s own examination of a **Change** before it gives a **Verdict**, carried out by reviewers that run inside the same **Sandbox**. It is the **Worker**'s claim about itself and never stands in for the **Operator**'s review.
_Avoid_: Review (on its own), code review, approval

**Ticket**:
An issue in an external tracker such as Linear or GitHub. A **Task** may refer to one by its identifier, and several **Tasks** may refer to the same one. The **Task** holds no copy of it: the **Worker** reads it from the tracker.
_Avoid_: Task, issue

**Verdict**:
A **Worker**'s closing recommendation on a **Task**: either that a pull request be opened straight away or that the **Operator** review the change first, together with the reasons. Only a **Task** whose **Task Kind** produces a pull request has a **Verdict**.
_Avoid_: Recommendation, outcome, result

**Decision**:
The **Operator**'s answer to a **Verdict** that asked for review first: approve, send back or reject. Releasing a **Task** is not a **Decision**.
_Avoid_: Approval, ruling, Judgement Call

**Leftover**:
Something of an ended **Task** that the **Coordinator** keeps on the **Operator**'s machine because deleting it could lose work: a review worktree the **Operator** edited, or a prototype commit kept for a **Task** whose **Task Kind** is report. It stays until the **Operator** deletes it.
_Avoid_: Orphan, residue, stale worktree

**Blocked**:
Said of a **Task** that no **Worker** may claim yet, because a **Task** it depends on is not complete.
_Avoid_: Stuck, waiting, on hold

**Stuck**:
Said of a claimed **Task** whose **Worker** has told the **Coordinator** that it cannot carry on without the **Operator**. It can happen at any **Stage**, and it ends when the **Worker** carries on.
_Avoid_: Blocked, paused, waiting

**Silent**:
Said of a **Worker** that holds a **Task** and that the **Coordinator** has not heard from for a set time. A **Worker** whose **Task** waits for the **Operator** is never silent.
_Avoid_: Dead, offline, idle

**Refusal**:
The **Coordinator**'s "no" to something a **Worker** asked of it, given with a reason and kept for the **Operator** to see. A **Refusal** changes nothing about the **Task**.
_Avoid_: Error, rejection, denial

**Alert**:
A message the **Coordinator** sends to the **Operator**, away from the board, when a **Task** cannot move until the **Operator** acts or when a **Worker**'s request fails its identity check. It is sent once when that begins and is not repeated while it lasts. It never carries a **Worker**'s own words.
_Avoid_: Notification, toast, reminder

**Usage**:
The model tokens a **Worker**'s **Sessions** spend, as Claude Code itself reports them, request by request. It is the **Worker**'s own account, kept for the **Operator** to compare, and the **Coordinator** never acts on it.
_Avoid_: Cost, spend, billing, telemetry, metrics
