# Usage accounting

Type: grilling
Status: resolved
Blocked by: 27

## Question

Every Worker runs on the Operator's one Claude subscription, and nothing in the map says where the tokens go. [Usage trial](27-usage-trial.md) showed that Claude Code's own export works from a Sandbox under the subscription sign-in, so Brig would not have to count tokens itself. Decide whether usage accounting is in v1 or deferred, and if it is in, its shape:

- **Which source.** The per-request events (each has its own time, and they are sent every 5 seconds), the counters (sent every 60 seconds, one figure per label per send), or no export at all, with the Coordinator reading the transcripts inside the Sandbox through `sbx exec`.
- **Who receives it.** The Coordinator, as one more thing a Worker may send to its own port or to a second port per Worker, or a separate collector the Coordinator knows nothing of. The numbers are Worker-written, so they are for accounting only and never enforce anything.
- **How it is switched on.** The `brig-worker` kit's `ENV` lines, or the `env` block of the Sandbox's Claude settings file, which `brig worker add` already merges into. Where the Worker name is set.
- **How a request is tied to a Task and a Stage.** `brig-worker` reporting the Session's id with its calls, or the Worker name and the time of each request against the times the Coordinator already holds.
- **What is kept.** Every request, or sums per Task, Stage and label. Whether the cost estimate is kept. Whether the Operator's email and account ids, which arrive on every record, are dropped.
- **What the Operator sees.** Whether the board shows it, where, and split by what: Task, Stage, review against the rest, model. Whether the host CLI shows it too.

Facts from the trial that bear on this:

- The events, the counters and the transcripts agree to the token. Every record carries the Worker name set through `OTEL_RESOURCE_ATTRIBUTES`.
- `skill.name` gives each built-in review and each kit skill its own name, as written, and a subagent inherits it. It lasts only for the turn that called the skill, so much of a `/brig-work` run is unlabelled: "not a review" has to be taken as the remainder, and plan against implement needs the Stage moves.
- The export takes the direct path through a per-port rule, as `http/protobuf` or gRPC. Claude Code's exporter does not use sbx's proxy.
- Variables set by a kit's `ENV` reach every process in the Sandbox, and its own `dockerd` and `containerd` then send their traces to the same endpoint. The settings file's `env` block is read by Claude Code only.
- The Bash tool has `CLAUDE_CODE_SESSION_ID`, equal to the exported `session.id`. `/clear` replaces it, so one Task may have several.
- Time alone is not enough in one case: a closed pane leaves the old Claude running for up to 30 seconds beside a new Session.
- Ending a Session with `pkill` through `sbx exec` sends the last counters; `sbx stop` loses up to 60 seconds of them and up to 5 seconds of events. This bears on [Provisioning leftovers](26-provisioning-leftovers.md), which chooses between the two.
- A request cut off in the middle of an answer is reported nowhere.
- Requests Claude Code makes for itself (a title, a quota check, a prompt suggestion every turn) were 9 of 31 requests in the full run's Session. They are in the export and not in the transcripts.
- `/usage` on the host shows nothing of a Worker's Sessions. Inside the Sandbox it shows that Sandbox's Sessions only.
- With `OTEL_LOG_TOOL_DETAILS=1` the events also carry tool inputs, the prompts given to subagents included. Nothing here needs it.

## Answer

Settled with the Operator over three rounds. Every recommendation was accepted, and the Operator's answer on what Usage is for widened the first one. Term added to `GLOSSARY.md`: Usage. ADR: [Usage arrives as Claude Code's own export on the Worker's port](../../../docs/adr/0011-usage-arrives-as-claude-codes-export-on-the-worker-port.md). The door rests on [Usage export trial](30-usage-export-trial.md), which has not run.

### In v1, and what it is for

- **Usage accounting is in v1.** Brig switches Claude Code's own export on, the Coordinator keeps what arrives, and the Operator reads it on the board and through the host CLI. Brig counts no tokens itself.
- **It is for tuning the factory loop.** The Operator wants to see what burns the subscription and then try other models and effort levels at different Stages. That cannot start until there is data, so v1 records and does nothing else.
- **It decides nothing.** The numbers are Worker-written. The Coordinator never pauses a Worker, holds back a claim or raises an Alert because of them.
- **Not a gauge of the plan's limits and not billing.** The export says nothing about limits, and the dollar figure is a list-price estimate, not a charge.
- **Workers' Sessions only.** The Lead and the Operator's own Claude Code draw on the same subscription and are not counted, so the board's figures never add up to the account's total. The board says so in words.

### Source

- **The request events alone**: one `claude_code.api_request` event for each request Claude Code makes, with its own time.
- **The counters are switched off.** A counter covers a 60-second window, which cannot be tied to a Stage.
- **Every other kind of event is dropped on arrival**, unread beyond its name and never stored. The same export carries twelve other kinds, prompts and tool calls among them.
- **Nothing is checked against the transcripts.**
- **Accepted losses.** A request cut off in the middle of an answer. The last 5 seconds when a Sandbox is stopped without the gentle first step of [Provisioning leftovers](26-provisioning-leftovers.md), which is therefore still worth having. Whatever the exporter drops while the Coordinator is down, which the trial measures.

### The door

- **The Worker's own port, with the Worker's token.** No second port and no second network rule.
- **OpenTelemetry's standard logs service** (`opentelemetry.proto.collector.logs.v1.LogsService`, method `Export`) is mounted on the Worker listener as a third service, beside the Worker service and the Attachment upload, with a size cap of its own.
- **The token check is the same one**, ahead of all routing. A token on the wrong port or a missing one is refused as for any call.
- **A lenient decoder of its own.** The strict codec cannot apply: the messages come from someone else's encoder and carry kinds of event Brig does not read. The decoder takes a fixed list of fields from request events and ignores everything else, and a checked conversion turns each event into a row or drops it. It is one more fuzz target.
- **If the trial fails**, the fallback is a second port for each Worker that takes the `http/protobuf` export [Usage trial](27-usage-trial.md) already proved.

### Switching it on

- **Only the `env` block of the Sandbox's user-level Claude settings file**, which `brig worker add` writes while it merges the rest.
- **Set:** `CLAUDE_CODE_ENABLE_TELEMETRY=1`, `OTEL_LOGS_EXPORTER=otlp`, `OTEL_EXPORTER_OTLP_PROTOCOL=grpc`, `OTEL_EXPORTER_OTLP_ENDPOINT` with the Worker's own Coordinator address, and `OTEL_EXPORTER_OTLP_HEADERS` with the Worker's token.
- **Not set:** `OTEL_METRICS_EXPORTER`, `OTEL_RESOURCE_ATTRIBUTES`, `OTEL_LOG_TOOL_DETAILS` and `OTEL_LOG_USER_PROMPTS`. The port and the token already identify the Worker, and a name in the payload is ignored.
- **Nothing in the `brig-worker` kit.** The values differ for each Worker and the kit is identical for all, and a kit's variables also made the Sandbox's own `dockerd` export.
- **Accepted.** The token sits in one more file inside the Sandbox, where it is already readable. A Worker can edit the file to stop or falsify its export.

### Tying a request to a Task and a Stage

- **By the Worker and the request's own time.** `brig-worker` reports nothing new.
- **Task:** the one the Worker held at that time.
- **Stage:** a Stage report arrives when its Stage ends, so a request belongs to the Stage whose report next follows it on that Task, with that report's Change and round. This is worked out when read and never stored.
- **Three buckets beside the Stages:**
  - **Waiting for the Operator**: between a "review first" Verdict and the Operator's decision.
  - **No report followed**: after a Task's last report while it was still held. The Stage is still in progress, or the Task was released or cancelled before the next report.
  - **No Task held.**
- **The Session id is kept as an opaque value** and ties nothing. So `/clear`, which replaces it, changes nothing.
- **A time later than its arrival** is replaced by the arrival time. The time is Worker-written like the rest.
- Two Sessions side by side, the one case where time was not enough, cannot happen since [Provisioning leftovers](26-provisioning-leftovers.md).

### What is kept

- **Every request as its own row**, never summed away and never pruned in v1. Roughly 200 bytes a row, so a thousand Tasks of a thousand requests come to about 200 MB.
- **A row holds:** the Worker, the request's time and its arrival time, the Session id, the API's request id, model, effort, speed, the request's source, skill name, agent name, the four token counts (input, output, cache read, cache write), the duration, and the list-price estimate.
- **Dropped on arrival and never logged:** the Operator's email, the organisation and account ids, the terminal type, and every field not listed above.
- **The estimate is kept** because it is the only single figure that weighs output against cache reads and one model against another. The board always calls it an estimate.
- **Which build ran.** At each claim the Coordinator records the claiming Worker's `brig-worker` version and kit hash. A reworded skill is invisible in the rows themselves, and without this two runs of a changed loop cannot be told apart once the Worker has been recreated.
- **A Task worked twice** (released from one Worker and started again by another) keeps both attempts' rows, told apart by Worker.

### Limits and refusals

The existing rules for a Worker port apply unchanged.

- **A size cap before decoding**, set from what the trial measures.
- **A cap on rows for each Worker in an hour**: 20,000 by default, a setting.
- **Each text field** is at most 64 characters from letters, digits and `- _ . : / [ ]`. **Each number** is within a fixed range. A row that breaks this is dropped and counted, with the field that failed.
- **A refused export** is listed under Refusals like any other refused request, and one with a bad token raises the existing Alert. No new kind of Alert.
- The narrow character set is what lets the labels be shown on the board and printed to the Lead as they are, without the marked blocks that Worker-written prose gets.

### What the Operator sees

- **A Usage section in the board's Task panel.**
  - One row for each Stage with its Change, then the two buckets a Task can have (waiting for the Operator, and no report followed), then a total. Usage sent while no Task was held belongs to no Task, so it is in the CSV only.
  - Each row gives the number of requests, the four token counts, the estimate, and the model and effort that ran.
  - Under Self-review there is a line for each review by name, taken from the skill name.
  - It updates as rows arrive.
  - It says in words that the figures are the Worker's own, that the estimate is not a charge, and that the Lead's and the Operator's own sessions are not counted.
- **Nothing elsewhere on the board.** No figure on a kanban card or in the All Tasks list, and no view across Tasks in v1.
- **Two host CLI commands.**
  - One prints that table for a Task.
  - One writes every row as CSV, with Project, Task, Repository, Stage, Change, round, `brig-worker` version and kit hash already worked out, filtered by Project, Task or date.
- **Why no view across Tasks.** Comparing across Tasks is the real aim, but which comparison matters is unknown until there is data, and the Lead can answer one from the CSV.

### An export is not a check-in

An arriving export counts for nothing but Usage. It never resets silence, and [Telling the Operator](25-telling-the-operator.md) stands as written. A check-in is `brig-worker`'s deliberate call and is where a Worker learns of a cancel.

### Details filled in while writing this up

Not put to the Operator as questions, except the first five, which the Operator saw as a list and accepted.

- A Worker may send Usage while it holds no Task. It is booked to the Worker alone.
- The Coordinator answers an export it could decode with success, even when it dropped rows from it, so the exporter does not send it again.
- Only the logs service is mounted. Metrics or traces sent to the port get `Unimplemented`.
- `brig worker add`'s self-check does not test the export, because it starts no Session.
- Where the OpenTelemetry message types come from (the `.proto` files copied into `brig-proto`, or the published crate) is settled by the trial.
- **Square brackets joined the character set** after the Operator agreed to it. A model name can end in a suffix such as `[1m]`, and a row dropped for that would lose real Usage. The trial records which characters real labels use.
- A request id counts once for each Worker. One Worker cannot block another's rows by sending their ids first.
- The completion report counts as a report, so requests between a Verdict (or the Operator's approval) and the completion report are booked as opening the pull requests.
- A report Task follows the same rule with its own Stages: plan, investigate, report.
- A removed or recreated Worker's rows stay with the Tasks it worked.
- A Task in progress that has no row yet says so in its Usage section, which is how a broken export shows.

### Facts found during this ticket

From the data [Usage trial](27-usage-trial.md) kept, at [../prototypes/usage-trial/data/](../prototypes/usage-trial/data/). Nothing new was run.

- 72 of the 79 request events carry `effort`. The seven without are the quota checks. All 79 carry `model`, `speed`, `duration_ms`, `request_id` and `cost_usd_micros`.
- The logs export carried thirteen kinds of event. The twelve that are not request events include `user_prompt`, `assistant_response`, `tool_result`, `tool_decision`, and the hook, plugin and MCP events.
- The largest logs export was 35,816 bytes.
- The trial switched both exporters on together. The logs exporter alone, and the token header, are untested.

### Considered and dropped

- **Deferring it whole.** Cheap to undo, but it would lose the numbers from the first weeks of v1, when the loop's settings are most in doubt.
- **The counters.** No time for each request.
- **The transcripts**, read by the host side through `sbx exec` or by `brig-worker` at each Stage report. No new door, but an undocumented format, and they miss Claude Code's own background requests, which were a third of the cache reads in the trial's full run.
- **A second port for each Worker with no token.** It would be the first door where a reachable port alone gets something. Kept as the fallback.
- **A separate collector the Coordinator knows nothing of.** It could not see the Stage reports.
- **The kit's `ENV` lines**, and a Worker name in `OTEL_RESOURCE_ATTRIBUTES`.
- **`brig-worker` reporting the Session id** with its calls.
- **Sums only**, for each Task, Stage and label.
- **A view across Tasks on the board.** A guess before there is data.
- **Counting an export as a check-in.**

### Passed to other tickets

- **[Usage export trial](30-usage-export-trial.md)** (new, task): the hands-on check the door rests on.
- **[Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)**, **[Worker provisioning](10-worker-provisioning.md)**, **[Board](11-board.md)** and **[Engineering baseline](14-engineering-baseline.md)** (resolved, comments added).
- **The Coordinator's interface** and **the host CLI and the Lead's skills** (map, not yet specified): see there.
- **Out of scope on the map:** choosing a model or an effort level for each Stage. v1 records only; the Operator experiments by hand, and every row shows the model and effort that actually ran.

## Comments

- **From [Provisioning leftovers](26-provisioning-leftovers.md).** The host side ends a Session with `pkill -TERM` through `sbx exec` first and `sbx stop` second, always both. So the last counters are sent at every ordinary end of a Session. They are lost only when the first step fails or `brig worker open` is killed outright. `brig worker open` also ends any Claude left in the Sandbox before it starts a Session, so two Sessions no longer run side by side after a closed pane. Transcripts are not deleted between Tasks.
- **From [Usage export trial](30-usage-export-trial.md).** The door stands: Claude Code's gRPC export reaches the hardened listener with the Worker's token and every limit on, switched on by the five variables alone, and the fallback is not needed. What the trial adds to this ticket:
  - **The exporter never sends anything twice.** Every refused export is lost, and so is everything sent while the Coordinator is down, and after a 10-minute outage the loss ran on for 43 seconds more, until the exporter reconnected. Nothing shows in the Session. "Accepted losses" above now has its measure, and answering a decoded export with success is the only answer that loses nothing more.
  - **The size cap can be 1 MiB.** The largest export was 71,376 bytes with 66 records, a record is about 1 kB, and the library's own bound of 512 records comes to about 0.67 MB.
  - **The message types come from the `.proto` files**, copied into `brig-proto`. They generated with nothing in the way; the published crate would add 8 crates and the OpenTelemetry SDK.
  - **Every request event had the fields a row needs**, 167 of 167, and every label fits the rule. No square bracket was seen: `sonnet[1m]` reports as `claude-sonnet-5-6`. A subagent type of our own arrives as `custom`.
  - **A Session that is never given a prompt still makes one row**, the quota check at start-up, booked to "no Task held" or to the Task as the times fall.
  - With the two content switches unset the export holds no prompt text, no answer and no tool input, only their lengths and sizes.
- **From [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md).** A "Stage report" is now a **Move**. A pull-request Task has a sixth Stage, open, so requests between an accepted "open" Verdict or an approval and the Move that reports the pull requests belong to it. A report Task has no Move for investigate, so every request after its plan Move belongs to the report Move: investigating and writing up are one bucket. The round on a row is the Coordinator's own numbering.
- **From [Coordinator interface: host half](32-coordinator-interface-host-half.md).** The read behind the CSV is paged, because every call is unary. The Coordinator's record of when it was running is a start time, a "last alive" time written every minute, and each wake from sleep; the Usage section names any stretch inside a Stage when it was down.

### 2026-12-29: from Interface limits and refusals

From [Interface limits and refusals](33-interface-limits-and-refusals.md). The export's size cap is 1 MiB, uncompressed. Exports have a rate bucket of their own, 20 at once and then one a second, so the limit on a Worker's other calls never touches them. An export over the bucket is refused and its Usage is lost, which only a flooding Worker reaches. A refused export folds into the Worker's one row for its kind of Refusal.

- **From [Spec open points](39-spec-open-points.md)**, settled on 2026-12-29. The ranges are fixed: a token count from 0 to 100,000,000, the duration from 0 to 3,600,000 ms, the price estimate from 0 to 1,000 USD.
