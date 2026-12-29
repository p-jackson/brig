# 15: A report Task runs to completion

**What to build:** A Worker that holds a report Task hands in a plan and then a report through `brig-worker`, and the Task is complete. The Worker is free for its next Task, the Tasks that depended on this one become ready, and the Lead reads the report on the host side inside marked blocks. This is the first Task to travel the whole way from `brig task add` to complete.

**Spec:** [Stages and Moves](../../v1-spec/spec.md#stages-and-moves), [Report Tasks](../../v1-spec/spec.md#report-tasks), [Attachments](../../v1-spec/spec.md#attachments), [Completion and what follows](../../v1-spec/spec.md#completion-and-what-follows), [7.1 Worker half](../../v1-spec/spec.md#71-worker-half), [7.4 Refusals](../../v1-spec/spec.md#74-refusals), [7.5 Limits](../../v1-spec/spec.md#75-limits), [8.2 Marked blocks](../../v1-spec/spec.md#82-marked-blocks) and [9.1 The commands](../../v1-spec/spec.md#91-the-commands).

**Blocked by:** [14](14-worker-claims-a-task-with-next.md).

**Status:** resolved

- [x] `brig-worker attach --task <id> --label <label> <file>` adds an Attachment through `AddAttachment` and prints its id. The upload is a separate instance of the service with its own size cap of `attachment_bytes` plus 16 KiB.
- [x] An Attachment is text only, records which Worker wrote it, and is never changed, removed, inspected or rewritten. Text over the cap is refused, never cut.
- [x] The same text again with the same label returns the same id, so a retry does not use up the cap. The Attachment past `attachments_per_claim` is a count Refusal with `ResourceExhausted`.
- [x] `brig-worker plan --task <id> --plan <attachment>` makes the `Plan` Move. A report Task's plan Move names only the plan Attachment, and the Task then shows the investigate Stage.
- [x] `brig-worker report --task <id> --report <attachment>` makes the `Report` Move, which completes the Task and ends the Claim. A commit is refused from a Worker with no Repository.
- [x] A Move the Stage order does not accept, such as a report before a plan, is an out-of-order Refusal with `FailedPrecondition`, and its detail names the Moves accepted next.
- [x] A Move names the Attachment ids it rests on. The Coordinator checks that each is on this Task, was written under this Claim, has the label the Move needs, and has not been used by an earlier Move.
- [x] A Move identical to the last accepted one is answered again in the same way.
- [x] Every accepted Move is kept with its time, its values and its Attachment ids.
- [x] The first line `brig-worker` prints is `accepted` or `refused: <kind>: <reason>`, and the details follow, among them the Moves accepted next.
- [x] Completion frees the Worker, so its next `brig-worker next` claims another Task, and Tasks that depended on this one go from blocked to ready.
- [x] A Worker that claims a dependent Task is handed the dependency's report in the `NextTask` answer, and reads it with `brig-worker attachment <id>` (`GetAttachment`), marked as another Worker's text.
- [x] A Worker reads Worker-written Attachments only on its own Task and its direct dependencies. Any other gets "not allowed", the same answer whether or not the Attachment exists.
- [x] On the host side `brig task show <id>` lists the Task's Attachments with their labels and who wrote each, and `brig task attachment <id>` prints one.
- [x] In text output, Worker-written text sits between an opening and a closing line that both carry the Worker's name and a random value made fresh for each invocation. In `--json` it is always an object with `worker` and `text`. `brig task list` prints none of it.
- [x] `brig task list` and `brig task show` show the Task as complete.
- [x] Not here: a report's commit and prototype branch, Follow-ups, Guidance, and the recording of Refusal rows.

## Comments

### 2026-12-29: built

- **Labels** are `plan` and `report` only. The others come with the Moves, or the Follow-ups, that need them. `AddAttachment` has no Change key yet for the same reason.
- **What a text may be.** Not blank, no control character but newline and tab, and at most `attachment_bytes`. So a file with Windows line endings is refused, as the spec's rule on control characters says. Too long and a control character have reasons of their own, because "a field does not hold what it should" does not tell a Worker what to change.
- **The same text** is known by its SHA-256 hash, under one Claim and one label, and a unique index holds it to that. Under a new Claim the same text is a new Attachment, because a Move rests only on what its own Claim wrote.
- **The two services** on a Worker port are told apart by a small router in `worker_service.rs`, behind the one gate, because tonic's own needs axum.
- **A Move made again** is compared with the last one accepted under the Worker's latest Claim on that Task. So a report whose answer was lost is accepted again after the Claim has ended, also when the Worker has claimed another Task since.
- **A complete Task is not "no longer held".** Any other call that names it is refused: no Task held, or not allowed when the Worker holds another.
- **Before `ConfirmStart`** a Move is refused as out of order, with no Moves accepted next. An Attachment is taken.
- **An Attachment a Move cannot rest on** is "not allowed" only when the Worker may not read it. One it may read, from an earlier Claim or a dependency, is out of order. An Attachment that is already used cannot be reached with a report Task's two Moves, because the label fails first or the Stage does. The check is there and is tested on a row put in by hand.
- **A commit** is refused from every Worker, one with a Repository included, because the Coordinator cannot fetch yet. `brig-worker report` has `--commit` so that the refusal can be seen. The ticket that brings commits narrows `CommitNotTaken` and stores the value: `moves` has the kind and the time, and the Attachment ids are in `move_attachments`, which is all these two Moves carry.
- **`attachments.claim_id`** may be null, for one the host side writes. Nothing does yet, and the queries leave such a row out.
- **Count** shares `ResourceExhausted` with the rate Refusal, which does not exist yet. An answer with that status and no detail reads as count until it does.
- **Marked blocks** are made by `Mark` in `brig-proto`, so that both programs print the same lines. `brig-worker attachment` marks the Worker's own text too. In `--json` the text of `brig task attachment` is under `content`.
- **`GetTask`** on the Worker half lists the Attachments the caller may read, as the spec says, and `brig-worker task` prints them. This is how a resumed Session finds the ids it wrote before.
- **`brig-worker attach`** exits 2 when the file cannot be read or is not UTF-8.
- **The protocol version** is now 4.
- **Fuzz targets:** `add_attachment_request`, `move_requests` and `marked_text`.
