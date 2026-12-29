# 13: Adding and reading report Tasks

**What to build:** The host side adds a Task to a Project with `brig task add` and reads it back with `brig task list` and `brig task show`. A Task that depends on another shows as blocked, and one with nothing in its way shows as ready. Only report Tasks that name no Repository can be added so far, because Repositories do not exist yet.

**Spec:** [Task](../../v1-spec/spec.md#task), [A Task's state](../../v1-spec/spec.md#a-tasks-state), [7.2 Host half](../../v1-spec/spec.md#72-host-half), [7.5 Limits](../../v1-spec/spec.md#75-limits) (caps on what the host side writes), [8.4 Tasks](../../v1-spec/spec.md#84-tasks) and [13. External Tickets](../../v1-spec/spec.md#13-external-tickets).

**Blocked by:** [12](12-projects-and-record-of-host-side-changes.md).

**Status:** resolved

- [x] `brig task add` with flags adds one Task and prints its id: `--project`, `--kind pull-request|report`, `--repo`, `--title`, `--description` or `--description-file`, `--ticket`, `--part-of`, `--min-risk`, `--priority` and `--depends-on <id>` (repeatable).
- [x] The call behind it is `AddTasks`, which takes one or many and adds all or nothing. The CLI sends one here; `--file` and `--follow-up` come later.
- [x] A Task's id is one global number.
- [x] The title is required and is one line of at most 200 bytes. The description is at most 64 KiB, required when the Task has no Ticket and optional when it has one.
- [x] An unknown Project is refused with `NotFound` and is not created.
- [x] A Ticket identifier is `ENG-123` or `owner/repo#12`. Anything else is refused, a bare `#12` included. Only the identifier is stored, with the "part of" mark.
- [x] Priority is low, normal or high, and normal by default.
- [x] A dependency names an existing Task of the same Project by id, with at most 50 for each Task. A Task of another Project, or one that does not exist, is refused.
- [x] `--repo` naming an unknown Repository is refused with `NotFound`, and a pull-request Task with no Repository is refused. So only report Tasks with no Repository are added until Repositories exist.
- [x] A new Task is blocked when a dependency is not complete, and ready otherwise. One function works out the state, shared by the text output and `--json`.
- [x] `brig task list [--project <name>] [--state <state>]` lists Tasks with their state in words, and `brig task show <id>` shows one Task's host-written fields, dependencies and state. Both take `--json`.
- [x] Each added Task is in the record of host-side changes with its door, and `brig task history <id>` shows that Task's own history.
- [x] Not here: `brig task edit`, `cancel`, `release` and `guide`, the batch file, the three warnings, the cycle check that edits and batches need, and the two-week fold.

## Comments

### 2026-12-29: built

- **The functions** are `add_tasks`, `tasks` and `task` of `Coordinator`, and `history` now takes a Task too. `NewTask` and `NewTasks` can be made only by the checked conversion, so the board and the scenario builder go through the same checks as the socket.
- **Every Task of a call is checked before any is added.** A Task cannot name the id that another Task of the same call is about to get. A refusal does not yet say which Task of the call it is about: the batch file brings the keys to name them by.
- **State** is worked out by `TaskState::of` in `brig-domain`, on the Coordinator, and sent as a value. The text output and `--json` print the same word for it.
- **`tasks.completed_at_ms`** is there because "blocked" needs it, and nothing writes it yet. [15](15-report-task-runs-to-completion.md) does. `complete` is already a state that `--state` takes; the other three of the spec are not, and come with what brings them about.
- **No Repository is stored or shown,** because every name is unknown until Repositories exist. The ticket that adds them adds the column, the field in the answers and the lookup, which is now a refusal in `project_to_add_to`.
- **A dependency** that does not exist is `NotFound`. One in another Project is `InvalidArgument`. The same id twice counts once.
- **A Task marked as part of its Ticket with no Ticket** is refused with `InvalidArgument`. The spec does not say so, but the mark means nothing then.
- **A title** has no control characters, and neither a title nor a description may be blank. A description may hold any character, as the spec limits only its size.
- **`--description`** takes text that starts with a bullet, `- `, and refuses any other that starts with a hyphen as bad usage. Without that, a `--description` with no value takes the next flag as its text. Such text goes in through `--description-file`.
- **A Ticket's number** has no leading zero and fits in 32 bits. A Linear team is at most 16 upper-case letters and digits, starting with a letter.
- **The words** for a kind, a state, a priority and a Risk Level are the same on the command line, in both outputs and in the database, such as `pull-request`. Each is written once, in `brig-domain`.
- **The list leaves out descriptions,** so that it stays far from the 4 MiB an answer may have. In `--json` one Task has the fields of the list, its `description`, and its `dependencies` with the title and state of each.
- **The record** has a `task_id` column, which `brig task history` reads by. An added Task is recorded with its id, its title and its Project's name at the time, and not with the rest: the ticket that adds `brig task edit` has to record what a field was before.
