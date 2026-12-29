# 12: Projects and the record of host-side changes

**What to build:** The Operator, or the Lead on the Operator's word, creates, renames and lists Projects with `brig project`. Every change is kept in the record of host-side changes with its time and its door, and `brig coordinator history` reads it back. This is the first host-side change to pass through every layer, and it sets the pattern the other host calls follow.

**Spec:** [Project](../../v1-spec/spec.md#project), [The record of host-side changes](../../v1-spec/spec.md#the-record-of-host-side-changes), [One layer, three doors](../../v1-spec/spec.md#one-layer-three-doors), [7.4 Refusals](../../v1-spec/spec.md#74-refusals) (host-side statuses) and [8.3 The commands](../../v1-spec/spec.md#83-the-commands).

**Blocked by:** [05](05-database-migrations-and-injected-clock.md).

**Status:** ready-for-agent

- [ ] `brig project add <name>` creates a Project through `CreateProject`. A Project is a name and nothing else.
- [ ] A name is 1 to 48 bytes of lower-case letters, digits and `-`, starting with a letter. Anything else is refused with `InvalidArgument`, caught by the checked conversion.
- [ ] A name already taken is refused with `AlreadyExists`. The command says why and exits 1.
- [ ] `brig project rename <old> <new>` renames through `RenameProject`. An unknown Project is `NotFound`, and a taken name is `AlreadyExists`.
- [ ] `brig project list` lists the Projects through `ListProjects`, with `--json`.
- [ ] There is no archive and no delete.
- [ ] Each create and rename is recorded with its time and the door it came through, which here is the socket.
- [ ] `brig coordinator history [--since <date>]` reads the record through `GetHistory`, with `--json`.
- [ ] The functions in `brig-coordinator` are the interface: the socket's handlers and the scenario builder call the same ones.
- [ ] With no Coordinator running, each command names `brig coordinator run` and exits 3.
