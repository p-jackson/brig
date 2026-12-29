# 14: A Worker claims a Task with `brig-worker next`

**What to build:** A Worker asks the Coordinator for work with `brig-worker next` and is handed the Task the Coordinator picks: the highest priority, then the oldest, among those claimable for it. The Worker starts the Task from an empty working directory, can read the other Tasks of its Project, and the host side sees who holds the Task. Workers here have no Repository and are registered by the scenario builder; the clone reset for a Worker with a Repository comes with Repositories.

**Spec:** [Claims](../../v1-spec/spec.md#claims), [What a Worker may do and read](../../v1-spec/spec.md#what-a-worker-may-do-and-read), [7.1 Worker half](../../v1-spec/spec.md#71-worker-half), [The reset](../../v1-spec/spec.md#the-reset), [A Worker with no Repository](../../v1-spec/spec.md#a-worker-with-no-repository), [Check-ins and silence](../../v1-spec/spec.md#check-ins-and-silence) and [9.1 The commands](../../v1-spec/spec.md#91-the-commands).

**Blocked by:** [06](06-worker-port-answers-hello.md), [13](13-adding-and-reading-report-tasks.md).

**Status:** ready-for-agent

- [ ] `NextTask` answers none, newly claimed or resumed. A Worker that already holds a Task gets that Task as resumed.
- [ ] The Coordinator picks the highest priority, then the oldest, among claimable Tasks. A Worker with no Repository is handed only report Tasks that name none. A blocked Task is never handed out, and a pending Worker is never handed a Task.
- [ ] A Worker holds one Task at a time. When two Workers ask at once for the only ready Task, one claims it and the other gets none.
- [ ] With a Task, the answer carries the host-written fields, each dependency with the report it produced, the Task's standing, and the Moves the Coordinator would accept next.
- [ ] The Claim is recorded with the `brig-worker` version and kit hash copied from its Worker. Claims never expire.
- [ ] `brig-worker next` runs the reset only when the Task is newly claimed, never when it is resumed. For a Worker with no Repository the reset gives an empty working directory and deletes the previous one, and deletes Claude's memory directories while leaving transcripts.
- [ ] `ConfirmStart` is sent once the reset has succeeded. Until then `NextTask` keeps answering "newly claimed", so a reset that died half-way runs again. An identical repeat of `ConfirmStart` is answered in the same way.
- [ ] `brig-worker next` prints the Task in full: the host-written fields, each dependency and what it produced, the standing and the Moves accepted next. On a newly claimed Task it also says the reset ran.
- [ ] With no Task held, only `Hello`, `NextTask` and `CheckIn` are answered. Any other call is an out-of-order Refusal with `FailedPrecondition`.
- [ ] `brig-worker tasks` (`ListProjectTasks`) lists every Task in the caller's Project with its title, Task Kind, Repository, state, holder, dependencies, priority and Ticket identifier, and no descriptions.
- [ ] `brig-worker task <id>` (`GetTask`) prints one Task's host-written fields in full.
- [ ] A Worker reads nothing from another Project. A call that names a Task outside its Project gets "not allowed" with `PermissionDenied`, the same answer whether or not the Task exists.
- [ ] Every answer to a call that names a Task says whether the caller still holds it.
- [ ] `brig-worker check-in` makes the bare `CheckIn` call and is answered with the Task the Worker holds. Every accepted call on the Worker service counts as a check-in, and the time of the last one is kept.
- [ ] On the host side `brig task list` and `brig task show` show the Task as claimed, with its holder and the plan Stage.
- [ ] Not here: `Stuck`, `Resume` and `Wait`, the check-in hook's own limits and messages, and "no longer held", which arrive with cancel and release.
