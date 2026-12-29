# 12: Projects and the record of host-side changes

**What to build:** The Operator, or the Lead on the Operator's word, creates, renames and lists Projects with `brig project`. Every change is kept in the record of host-side changes with its time and its door, and `brig coordinator history` reads it back. This is the first host-side change to pass through every layer, and it sets the pattern the other host calls follow.

**Spec:** [Project](../../v1-spec/spec.md#project), [The record of host-side changes](../../v1-spec/spec.md#the-record-of-host-side-changes), [One layer, three doors](../../v1-spec/spec.md#one-layer-three-doors), [7.4 Refusals](../../v1-spec/spec.md#74-refusals) (host-side statuses) and [8.3 The commands](../../v1-spec/spec.md#83-the-commands).

**Blocked by:** [05](05-database-migrations-and-injected-clock.md).

**Status:** resolved

- [x] `brig project add <name>` creates a Project through `CreateProject`. A Project is a name and nothing else.
- [x] A name is 1 to 48 bytes of lower-case letters, digits and `-`, starting with a letter. Anything else is refused with `InvalidArgument`, caught by the checked conversion.
- [x] A name already taken is refused with `AlreadyExists`. The command says why and exits 1.
- [x] `brig project rename <old> <new>` renames through `RenameProject`. An unknown Project is `NotFound`, and a taken name is `AlreadyExists`.
- [x] `brig project list` lists the Projects through `ListProjects`, with `--json`.
- [x] There is no archive and no delete.
- [x] Each create and rename is recorded with its time and the door it came through, which here is the socket.
- [x] `brig coordinator history [--since <date>]` reads the record through `GetHistory`, with `--json`.
- [x] The functions in `brig-coordinator` are the interface: the socket's handlers and the scenario builder call the same ones.
- [x] With no Coordinator running, each command names `brig coordinator run` and exits 3.

## Comments

### 2026-12-29: built

- **The pattern for a host call.** The message is converted by a `TryFrom` in `brig-domain`, whose error is `Malformed` and names the field. The handler in `host_service.rs` calls a function of `Coordinator` with `Door::Socket` and turns a `ChangeError` into its status. The function reads the `Clock` and hands over to `Store`, where the change and its entry in the record are written in one transaction, begun with `BEGIN IMMEDIATE` so that what it looked up still holds when it writes. A change that is refused leaves nothing in the record.
- **The functions** are `create_project`, `rename_project`, `projects` and `history` of `Coordinator`. The CLI test of the record calls them through `with_coordinator`, as the scenario builder does, with the injected clock.
- **Registering a Worker is not recorded yet.** `register_worker` came with [06](06-worker-port-answers-hello.md), has no command and takes no door. The ticket that adds `brig worker add` has to record it.
- **The record** is the table `host_side_changes`: the time, the door, and what was changed as JSON in the shape of the `Change` enum. A new kind of change is a new variant and needs no migration, but a variant or field that has been released keeps its name. An entry holds names as they were then. A reader that needs one Task's entries will need a column of its own to find them by.
- **Renaming a Project to the name it has** is `AlreadyExists`, and is not recorded.
- **A badly shaped old name** in a rename is `InvalidArgument` and not `NotFound`, because the conversion comes first.
- **`--since`** takes a day as `2026-12-29` and nothing longer, and starts at that day's first moment in the Operator's time zone. Times in the text output are in that time zone too. In `--json` they are `at_ms`.
- **In `--json`** a list is an object with one key, `projects` or `changes`, as in the answer it came from. `add` and `rename` print nothing when they succeed.
- **The generated servers have default answers** ("not implemented"), so a test's stand-in for the Coordinator writes only the calls it is about. The real services deny `clippy::missing_trait_methods`, so a call one leaves out still fails the checks.
- **A Coordinator older than the `brig` that calls it** may not know the call. The command then says to restart it and exits 1. A kind of change the `brig` does not know is shown as such.
- **`GetHistory` is not paged.** An answer over tonic's 4 MiB, which is tens of thousands of changes, is not read, and the command says to start from a later day with `--since`.
