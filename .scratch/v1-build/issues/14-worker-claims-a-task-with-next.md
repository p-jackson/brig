# 14: A Worker claims a Task with `brig-worker next`

**What to build:** A Worker asks the Coordinator for work with `brig-worker next` and is handed the Task the Coordinator picks: the highest priority, then the oldest, among those claimable for it. The Worker starts the Task from an empty working directory, can read the other Tasks of its Project, and the host side sees who holds the Task. Workers here have no Repository and are registered by the scenario builder; the clone reset for a Worker with a Repository comes with Repositories.

**Spec:** [Claims](../../v1-spec/spec.md#claims), [What a Worker may do and read](../../v1-spec/spec.md#what-a-worker-may-do-and-read), [7.1 Worker half](../../v1-spec/spec.md#71-worker-half), [The reset](../../v1-spec/spec.md#the-reset), [A Worker with no Repository](../../v1-spec/spec.md#a-worker-with-no-repository), [Check-ins and silence](../../v1-spec/spec.md#check-ins-and-silence) and [9.1 The commands](../../v1-spec/spec.md#91-the-commands).

**Blocked by:** [06](06-worker-port-answers-hello.md), [13](13-adding-and-reading-report-tasks.md).

**Status:** resolved

- [x] `NextTask` answers none, newly claimed or resumed. A Worker that already holds a Task gets that Task as resumed.
- [x] The Coordinator picks the highest priority, then the oldest, among claimable Tasks. A Worker with no Repository is handed only report Tasks that name none. A blocked Task is never handed out, and a pending Worker is never handed a Task.
- [x] A Worker holds one Task at a time. When two Workers ask at once for the only ready Task, one claims it and the other gets none.
- [x] With a Task, the answer carries the host-written fields, each dependency with the report it produced, the Task's standing, and the Moves the Coordinator would accept next.
- [x] The Claim is recorded with the `brig-worker` version and kit hash copied from its Worker. Claims never expire.
- [x] `brig-worker next` runs the reset only when the Task is newly claimed, never when it is resumed. For a Worker with no Repository the reset gives an empty working directory and deletes the previous one, and deletes Claude's memory directories while leaving transcripts.
- [x] `ConfirmStart` is sent once the reset has succeeded. Until then `NextTask` keeps answering "newly claimed", so a reset that died half-way runs again. An identical repeat of `ConfirmStart` is answered in the same way.
- [x] `brig-worker next` prints the Task in full: the host-written fields, each dependency and what it produced, the standing and the Moves accepted next. On a newly claimed Task it also says the reset ran.
- [x] With no Task held, only `Hello`, `NextTask` and `CheckIn` are answered. Any other call is an out-of-order Refusal with `FailedPrecondition`.
- [x] `brig-worker tasks` (`ListProjectTasks`) lists every Task in the caller's Project with its title, Task Kind, Repository, state, holder, dependencies, priority and Ticket identifier, and no descriptions.
- [x] `brig-worker task <id>` (`GetTask`) prints one Task's host-written fields in full.
- [x] A Worker reads nothing from another Project. A call that names a Task outside its Project gets "not allowed" with `PermissionDenied`, the same answer whether or not the Task exists.
- [x] Every answer to a call that names a Task says whether the caller still holds it.
- [x] `brig-worker check-in` makes the bare `CheckIn` call and is answered with the Task the Worker holds. Every accepted call on the Worker service counts as a check-in, and the time of the last one is kept.
- [x] On the host side `brig task list` and `brig task show` show the Task as claimed, with its holder and the plan Stage.
- [x] Not here: `Stuck`, `Resume` and `Wait`, the check-in hook's own limits and messages, and "no longer held", which arrive with cancel and release.

## Comments

### 2026-12-29: built

- **The two open boxes** are done but for one part: a dependency comes with its id, title, state and other fields, and not with the report it produced. There are no Attachments yet, so there is no report to name. [15](15-report-task-runs-to-completion.md) brings both and asks for the same thing.
- **One call is one transaction.** The check-in, the Worker's Claim, what is read and what is changed are one `BEGIN IMMEDIATE` transaction, so two Workers that ask at once are answered one after the other. A refused call is rolled back, so it does not count as a check-in. `Hello` counts, from a pending Worker too.
- **A pending Worker** is refused every call but `Hello` as out of order, with a reason of its own. The spec does not give the case a kind.
- **`claims`** has `ended_at_ms`, which nothing writes yet. Two partial unique indexes allow one open Claim for each Task and each Worker. The ticket that ends Claims only has to write the time.
- **Picking** works on the same state every door shows, and hands out report Tasks only. No Task has a Repository yet, so nothing is stored or shown of one, in `brig-worker tasks` either. The ticket that adds Repositories has to widen `first_claimable`.
- **Stages and Moves** are `plan` only, in `brig-domain`. Any Move that ends a Stage brings the next ones.
- **The reset** empties `~/workspace`, which is where sbx starts a Sandbox with no workspace. It is emptied in place, not replaced, because the Session's shell stands in it. A link is deleted and never followed, and a read-only directory, such as Go's module cache, is made writable and deleted.
- **One `next` at a time.** It holds a lock on `~/.brig-worker.lock` from before `NextTask` until after `ConfirmStart`. Without it, a second run started during a slow reset would also be told "newly claimed", and could delete what the Session had written since.
- **`next` runs only in a Sandbox.** It deletes Claude's memory, which on the host side is the Operator's own. So it asks for `SANDBOX_NAME`, which sbx sets, and exits 2 without it, before it makes any call. This guards against an accident and is not a control.
- **A Worker with a Repository** claims nothing yet: `next` makes the `Hello` call first and stops, so that a clone is never taken for a working directory. The Coordinator itself would hand it a Task.
- **A reset that failed** prints the error on standard error and exits 1. Saying it is stuck comes with `Stuck`.
- **The last check-in** is in what `workers()` returns. Nothing shows it yet.
- **Beside [07](07-worker-port-limits-typed-refusals-and-shutdown.md),** which was built at the same time. Out of order and version share a status, so a detail was needed to tell them apart. `Refusal`, `RefusalReason`, `RefusalKind` and `Coordinator::call` have the names and shape 07 gives them, holding only what is used here, and the reasons are numbered after 07's. When both are in, keep 07's and add the three reasons `NOT_ALLOWED`, `NO_TASK_HELD` and `WORKER_PENDING` and the two kinds. The protocol version here is 3, because 07 took 2.

### 2026-12-29: the two open boxes

[15](15-report-task-runs-to-completion.md) added the report to each dependency, so both are done.
