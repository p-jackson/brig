# 15: A report Task runs to completion

**What to build:** A Worker that holds a report Task hands in a plan and then a report through `brig-worker`, and the Task is complete. The Worker is free for its next Task, the Tasks that depended on this one become ready, and the Lead reads the report on the host side inside marked blocks. This is the first Task to travel the whole way from `brig task add` to complete.

**Spec:** [Stages and Moves](../../v1-spec/spec.md#stages-and-moves), [Report Tasks](../../v1-spec/spec.md#report-tasks), [Attachments](../../v1-spec/spec.md#attachments), [Completion and what follows](../../v1-spec/spec.md#completion-and-what-follows), [7.1 Worker half](../../v1-spec/spec.md#71-worker-half), [7.4 Refusals](../../v1-spec/spec.md#74-refusals), [7.5 Limits](../../v1-spec/spec.md#75-limits), [8.2 Marked blocks](../../v1-spec/spec.md#82-marked-blocks) and [9.1 The commands](../../v1-spec/spec.md#91-the-commands).

**Blocked by:** [14](14-worker-claims-a-task-with-next.md).

**Status:** ready-for-agent

- [ ] `brig-worker attach --task <id> --label <label> <file>` adds an Attachment through `AddAttachment` and prints its id. The upload is a separate instance of the service with its own size cap of `attachment_bytes` plus 16 KiB.
- [ ] An Attachment is text only, records which Worker wrote it, and is never changed, removed, inspected or rewritten. Text over the cap is refused, never cut.
- [ ] The same text again with the same label returns the same id, so a retry does not use up the cap. The Attachment past `attachments_per_claim` is a count Refusal with `ResourceExhausted`.
- [ ] `brig-worker plan --task <id> --plan <attachment>` makes the `Plan` Move. A report Task's plan Move names only the plan Attachment, and the Task then shows the investigate Stage.
- [ ] `brig-worker report --task <id> --report <attachment>` makes the `Report` Move, which completes the Task and ends the Claim. A commit is refused from a Worker with no Repository.
- [ ] A Move the Stage order does not accept, such as a report before a plan, is an out-of-order Refusal with `FailedPrecondition`, and its detail names the Moves accepted next.
- [ ] A Move names the Attachment ids it rests on. The Coordinator checks that each is on this Task, was written under this Claim, has the label the Move needs, and has not been used by an earlier Move.
- [ ] A Move identical to the last accepted one is answered again in the same way.
- [ ] Every accepted Move is kept with its time, its values and its Attachment ids.
- [ ] The first line `brig-worker` prints is `accepted` or `refused: <kind>: <reason>`, and the details follow, among them the Moves accepted next.
- [ ] Completion frees the Worker, so its next `brig-worker next` claims another Task, and Tasks that depended on this one go from blocked to ready.
- [ ] A Worker that claims a dependent Task is handed the dependency's report in the `NextTask` answer, and reads it with `brig-worker attachment <id>` (`GetAttachment`), marked as another Worker's text.
- [ ] A Worker reads Worker-written Attachments only on its own Task and its direct dependencies. Any other gets "not allowed", the same answer whether or not the Attachment exists.
- [ ] On the host side `brig task show <id>` lists the Task's Attachments with their labels and who wrote each, and `brig task attachment <id>` prints one.
- [ ] In text output, Worker-written text sits between an opening and a closing line that both carry the Worker's name and a random value made fresh for each invocation. In `--json` it is always an object with `worker` and `text`. `brig task list` prints none of it.
- [ ] `brig task list` and `brig task show` show the Task as complete.
- [ ] Not here: a report's commit and prototype branch, Follow-ups, Guidance, and the recording of Refusal rows.
