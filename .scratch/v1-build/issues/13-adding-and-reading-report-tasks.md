# 13: Adding and reading report Tasks

**What to build:** The host side adds a Task to a Project with `brig task add` and reads it back with `brig task list` and `brig task show`. A Task that depends on another shows as blocked, and one with nothing in its way shows as ready. Only report Tasks that name no Repository can be added so far, because Repositories do not exist yet.

**Spec:** [Task](../../v1-spec/spec.md#task), [A Task's state](../../v1-spec/spec.md#a-tasks-state), [7.2 Host half](../../v1-spec/spec.md#72-host-half), [7.5 Limits](../../v1-spec/spec.md#75-limits) (caps on what the host side writes), [8.4 Tasks](../../v1-spec/spec.md#84-tasks) and [13. External Tickets](../../v1-spec/spec.md#13-external-tickets).

**Blocked by:** [12](12-projects-and-record-of-host-side-changes.md).

**Status:** ready-for-agent

- [ ] `brig task add` with flags adds one Task and prints its id: `--project`, `--kind pull-request|report`, `--repo`, `--title`, `--description` or `--description-file`, `--ticket`, `--part-of`, `--min-risk`, `--priority` and `--depends-on <id>` (repeatable).
- [ ] The call behind it is `AddTasks`, which takes one or many and adds all or nothing. The CLI sends one here; `--file` and `--follow-up` come later.
- [ ] A Task's id is one global number.
- [ ] The title is required and is one line of at most 200 bytes. The description is at most 64 KiB, required when the Task has no Ticket and optional when it has one.
- [ ] An unknown Project is refused with `NotFound` and is not created.
- [ ] A Ticket identifier is `ENG-123` or `owner/repo#12`. Anything else is refused, a bare `#12` included. Only the identifier is stored, with the "part of" mark.
- [ ] Priority is low, normal or high, and normal by default.
- [ ] A dependency names an existing Task of the same Project by id, with at most 50 for each Task. A Task of another Project, or one that does not exist, is refused.
- [ ] `--repo` naming an unknown Repository is refused with `NotFound`, and a pull-request Task with no Repository is refused. So only report Tasks with no Repository are added until Repositories exist.
- [ ] A new Task is blocked when a dependency is not complete, and ready otherwise. One function works out the state, shared by the text output and `--json`.
- [ ] `brig task list [--project <name>] [--state <state>]` lists Tasks with their state in words, and `brig task show <id>` shows one Task's host-written fields, dependencies and state. Both take `--json`.
- [ ] Each added Task is in the record of host-side changes with its door, and `brig task history <id>` shows that Task's own history.
- [ ] Not here: `brig task edit`, `cancel`, `release` and `guide`, the batch file, the three warnings, the cycle check that edits and batches need, and the two-week fold.
