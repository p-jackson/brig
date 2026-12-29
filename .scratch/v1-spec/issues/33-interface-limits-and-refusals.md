# Interface limits and refusals

Type: grilling
Status: resolved

## Question

Decide the rules that hold for every call on both halves of the Coordinator's interface: the size caps, the rate limits, the HTTP/2 settings, how long a held call lasts, which status each kind of refusal gets, how a refusal is recorded, and the schema rules the `.proto` files follow. The calls themselves are [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md) and [Coordinator interface: host half](32-coordinator-interface-host-half.md); this ticket sets the rules by kind of refusal and kind of call, not call by call.

What closed tickets have already fixed or left to fix:

- **Caps on what a Worker supplies**, enforced before a message is decoded where the protocol allows it, with defaults changeable in configuration: 1 MiB for each Attachment, 200 Attachments for each Task, a cap on any request body, and a request rate limit for each Worker. ([Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md))
- **A size cap is set per service in tonic**, so the Attachment upload is a service of its own, and so is OpenTelemetry's logs service. ([Engineering baseline](14-engineering-baseline.md), [Usage accounting](29-usage-accounting.md))
- **The logs service's cap is to fix.** 1 MiB is suggested, against a largest export of 71 kB and an inferred bound of 0.67 MB. The listener is built without gzip, so the cap measures uncompressed bytes. ([Usage export trial](30-usage-export-trial.md))
- **Usage has limits of its own**: a cap on rows for each Worker in an hour (20,000 by default) and limits on each label field. A row that breaks them is dropped and counted, and the export is still answered with success. ([Usage accounting](29-usage-accounting.md))
- **An export is refused for nothing but the token and the size cap.** The exporter sends nothing twice and treats every status alike, so any other refusal is a silent loss of Usage. The request rate limit has to leave exports alone or sit well above one every 5 seconds. ([Usage export trial](30-usage-export-trial.md))
- **Which status a refusal uses is to fix.** The statuses a Worker sees today are `Unauthenticated`, `OutOfRange`, `InvalidArgument` and `Unimplemented`. ([Engineering baseline](14-engineering-baseline.md), [gRPC trial](28-grpc-trial.md))
- **Every refusal is recorded and shown to the Operator.** A failed token check is the only one that raises an Alert. ([Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md), [Telling the Operator](25-telling-the-operator.md))
- **The keepalive values are to fix.** 30 seconds with a 20-second timeout was shown to work under a 10-minute hold and to drop a frozen caller after 50 seconds. ([gRPC trial](28-grpc-trial.md))
- **The window size is to fix.** 65,535 bytes bounds a refused upload at about 66 kB and costs a 1 MiB upload about 8 ms. ([gRPC trial](28-grpc-trial.md))
- **Connections.** At most 8 for each Worker port were tried. The exporter holds one for a whole Session, and two if a Worker switches the metrics exporter on. ([gRPC trial](28-grpc-trial.md), [Usage export trial](30-usage-export-trial.md))
- **Who is calling.** A Worker's connection always comes from `127.0.0.1` with `:authority` `host.docker.internal:<port>`, so only the port and the token identify it. ([gRPC trial](28-grpc-trial.md))
- **How long the long poll holds, and what shutdown does to a held call.** tonic drains calls in flight with no deadline of its own. ([Engineering baseline](14-engineering-baseline.md))
- **How Worker ports are chosen**, given that tests run two Coordinators side by side. ([Engineering baseline](14-engineering-baseline.md))
- **The schema rules the strict codec needs**: a `map` field is an ordered map, and no `oneof` straddles another field's number. ([Engineering baseline](14-engineering-baseline.md))
- **From the Worker half.** ([Coordinator interface: Worker half](31-coordinator-interface-worker-half.md))
  - **Caps to set** on every text field and list a Worker sends: Change keys, stuck reasons, a Judgement Call's two sentences, custom Sensitive Area names, the Verdict's file lists, and the number of Changes in a plan.
  - **Two calls run a fetch.** The implement Move, and a report Move that names a commit, fetch from the Sandbox inside the call, so they take as long as a fetch. A failed fetch is a refusal the Worker may retry.
  - **Repeats are answered, not refused.** A Move identical to the last accepted one gets the same answer again. An Attachment upload identical to an earlier one returns the same id and does not count toward the 200.
  - **"No longer held."** Every answer to a call that names a Task says whether the caller still holds it, so that needs a status or a field.
  - **The protocol version** travels with every call and is checked straight after the token.
  - **Check-ins** arrive at most once every 5 minutes for each Worker, from a hook, beside its other calls.
  - **How long `Wait` holds** is still this ticket's. It answers at once when the Task is not waiting for anything.
- **From the host half.** ([Coordinator interface: host half](32-coordinator-interface-host-half.md))
  - **A second held call.** `HoldPane` is held on the unix socket by `brig worker open` for as long as it runs and is also the loop's wait. How long it holds and what a restart does to it are this ticket's.
  - **Caps on host-written text**: titles, descriptions, guidance, feedback, the reason on cancel and reject, pattern text, the number of patterns for a Repository and the number of Tasks in one `AddTasks`.
  - **Refusals are read folded**, one row for each Worker and kind with a count, first time, last time and latest detail, and each row carries a mark for whether the Operator has seen it. How a refusal is recorded has to allow that.
  - **`ListUsage` is paged.** Its page size is this ticket's.
  - **The statuses of host-side refusals**: a frozen Task, an unknown Project, a cycle, a Repository still in use, a second holder of a pane, a Decision that names an older Verdict.

## Answer

Settled with the Operator over three rounds on 2026-12-29. The third round was needed because [Coordinator interface: host half](32-coordinator-interface-host-half.md) was resolved while this ticket was open, and its fold and its count replaced two answers of round 2. Term added to `GLOSSARY.md`: Refusal. No ADR: nothing here is both hard to reverse and surprising.

### Words

- **Refusal.** The Coordinator's "no" to something a Worker asked of it, given with a reason and kept for the Operator to see. It changes nothing about the Task. "Reject" stays a Decision.
- **Kind.** Each Refusal has one of eleven kinds, listed under the statuses below. A kind is what rows fold by.
- **Boundary and loop.** A boundary Refusal points at a broken or steered Worker. A loop Refusal is the factory loop working as designed.

### The form of a Refusal

- **Every Refusal is a gRPC error status.** A response message only ever describes acceptance.
- **It carries one typed detail message of ours**, at most 4 KiB:
  - a reason from a fixed list;
  - the field that failed, when there is one;
  - the Moves accepted next, for an out-of-order Move;
  - the causes with their Change keys, for a refused Verdict;
  - how long to wait, for a rate Refusal.
- **The detail never carries a file list.** The files of a Watched Path match are in the implement Move's answer.
- **Three Refusals have no detail**, because tonic answers before our code runs or because nothing should be told: identity, size, and tonic's own unknown call.
- **The Coordinator never rewrites what a Worker said.** Text over a cap is refused, never cut.

### Losing the hold is an answer

- **A call that names a Task the Worker held under its latest Claim**, since cancelled, rejected or released, gets an ordinary answer that says "no longer held". Nothing is recorded.
- **A call that names a Task the Worker never held**, or a Task or Attachment outside its reading scope, is a Refusal of the kind "not allowed". The answer is the same whether or not the thing exists, so a Worker cannot probe for ids.

### Kinds and statuses

| Kind | Group | Status | Cases |
|---|---|---|---|
| Identity | boundary | `Unauthenticated` | No token, a wrong token, another port's token. |
| Unknown call | boundary | `Unimplemented` | An unknown method or service, a host method on a Worker port, a compressed request, a metrics or traces export. |
| Rate | boundary | `ResourceExhausted` | Over a bucket. |
| Version | boundary | `FailedPrecondition` | The protocol version header is missing or not supported. The reason says the Worker must be recreated. |
| Size | boundary | `OutOfRange` | A message over its service's cap. tonic's own answer, kept as it is. |
| Malformed | boundary | `InvalidArgument` | Not protobuf, an unknown field, an encoding that is not canonical, a missing field, text over its cap, a bad character, a wrongly shaped commit id, branch name or URL. |
| Not allowed | boundary | `PermissionDenied` | A Task never held, or a Task or Attachment outside the reading scope. |
| Count | boundary | `ResourceExhausted` | The 201st Attachment of a Claim, the 101st stuck reason. |
| Out of order | loop | `FailedPrecondition` | A Move the Stage order does not accept, a required result missing, a commit that is not the recorded head, an Attachment with the wrong label or already used, "open" with a cause, "review first" with none, a call that needs a Task from a Worker that holds none. |
| Try again | loop | `Unavailable` | A fetch inside an implement or report Move failed or ran out of time, or the Coordinator is stopping. |
| Coordinator's fault | own | `Internal` | A bug or a database error. |

- **The status tells `brig-worker` what to do**, and the reason says which case it was.
- **An expired deadline is `Cancelled`**, tonic's own answer. It is not a kind and is not recorded.

### The order of the checks

The first failure answers.

1. The connection cap and the handshake limit, before any request exists.
2. The token.
3. The route, so an unknown call is told apart only to a caller with a valid token.
4. The rate limit, which needs the route because exports have a bucket of their own.
5. The protocol version, on Brig's own two services only. The exporter sends no version.
6. The size cap, before decoding.
7. The strict codec, then the checked conversion into domain types.
8. Whether the caller may name this Task or Attachment.
9. Count caps and the Stage order.

Round 2's table listed the count kind beside rate. A count can only be checked once the request is decoded and the Task is known, so it runs at step 9.

### Caps on what a Worker writes

All sizes are bytes of UTF-8. Control characters are refused, except newline and tab in multi-line text.

| What | Cap |
|---|---|
| Change key | 1 to 32 bytes: lower-case letters, digits and `-`, starting with a letter |
| Changes in a plan Move | 12 |
| Custom Sensitive Area name | 1 to 48 bytes, same characters as a key; 8 for each Change beside the fixed twelve |
| Judgement Calls | 8 for each Change; each sentence one line of at most 500 bytes |
| Stuck reason | 2,000 bytes; 100 kept for each Claim |
| Files the Verdict names | 50 for each Change; a path at most 1,024 bytes |
| Branch name | 200 bytes, valid under git's ref-name rules |
| Pull request URL | 300 bytes, fixed shape |
| Commit id | 40 lower-case hex digits |
| Attachment | 1 MiB of text (`attachment_bytes`) |
| Attachments | 200 Worker-written for each Claim (`attachments_per_claim`) |
| Message: Worker service | 64 KiB |
| Message: Attachment upload | `attachment_bytes` plus 16 KiB |
| Message: Usage export | 1 MiB, uncompressed |

- **The Attachment count is for each Claim, not each Task.** This amends [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md). A Task released and taken again would otherwise start with part of its allowance gone.
- **Lists the Coordinator computes** (Watched Path matches, files) are cut at 200 entries in an answer, with the total.
- **No answer to a Worker is paged in v1.** `brig-worker` accepts answers up to tonic's default of 4 MiB.
- Usage keeps the limits [Usage accounting](29-usage-accounting.md) gave it: the rows for each Worker in an hour and the rule for each label.

### Caps on what the host side writes

The host side is trusted. These guard against accidents and keep every answer to a Worker inside its 4 MiB.

| What | Cap |
|---|---|
| Name of a Project, Repository or Worker | 1 to 48 bytes: lower-case letters, digits and `-`, starting with a letter |
| Task title | One line of 200 bytes |
| Task description | 64 KiB |
| Reason on cancel, reject or release | 2,000 bytes |
| Guidance and feedback | Attachments, so `attachment_bytes` |
| Watched Path pattern | 200 bytes, with a label of one line of 100 bytes; 200 patterns for each Repository |
| Tasks in one `AddTasks` | 200 |
| Dependencies of one Task | 50 |
| Message on the host service | 4 MiB |
| `ListUsage` page | 1,000 rows, about 200 kB |

- No count cap and no rate limit apply to the host side.
- **`ListUsage`** takes the last row's id to give the next page. The CSV export loops until a page comes back short. The page size is a constant.

### Rate limits

Each Worker has two token buckets, counted after the token check and the route.

- **Brig's own two services:** 60 calls at once, then one a second (`worker_calls_per_minute`). A held `Wait` counts once.
- **Usage exports:** 20 at once, then one a second, five times the honest rate of one every 5 seconds. An export over it is refused and that Usage is lost. This adds a third cause to the two [Usage export trial](30-usage-export-trial.md) allowed, the token and the size cap; only a flooding Worker reaches it.
- **Requests with a bad token are not limited.** They cost no body read, and the connection limits bound them.

### HTTP/2 and connection limits

Fixed constants, not settings.

| Limit | Value |
|---|---|
| Keepalive ping | Every 30 seconds, with a 20-second timeout |
| Stream and connection windows | 65,535 bytes |
| Concurrent streams for each connection | 8 |
| Resets after protocol errors | 32 |
| Connections for each Worker port | 16 |
| Time to finish the HTTP/2 handshake | 10 seconds |

- **16 connections, not the 8 the trials ran with.** The exporter holds 1 or 2, a held `Wait` holds 1, and four review subagents uploading at once, plus the check-in hook, reach 8 exactly.
- **The handshake limit is our own code** in the accept loop. tonic has no timer for a connection that never finishes the handshake.
- **The unix socket gets the same settings from the same code**, with no connection cap and no rate limit.
- HTTP/1.1 stays refused and compression stays off.

### Held calls and time limits

- **`Wait` holds for at most 9 minutes**, then answers "nothing yet" as an ordinary answer. `brig-worker` may ask for less. It is a constant.
  - Claude Code's Bash tool gives a command 10 minutes at most.
  - Silence starts at 15 minutes, no hook fires during a held call, and each `Wait` that returns and starts again is a check-in.
- **A second `Wait` on the same Task** ends the older one with "nothing yet".
- **`HoldPane` has no time limit.** It ends when the Worker's standing changes, the holder goes away, or the Coordinator stops. A dead holder is seen at once because its socket closes. A limit like `Wait`'s would open a gap in which a second holder could take the pane.
- **The Coordinator's own time limits:**

  | Call | Limit |
  |---|---|
  | An ordinary call | 30 seconds |
  | An implement or report Move | 90 seconds; the fetch inside it is stopped at 60 seconds and answered "try again" |
  | `Wait` | The hold plus 30 seconds |
  | `HoldPane` | None |

### Stopping and restarting

- **On a stop signal:**
  1. The listeners close.
  2. Every held `Wait` and `HoldPane` is answered at once with "try again", so no model turn is spent on it.
  3. Other calls get 5 seconds to finish.
  4. Every connection is dropped, silent ones included, and the process exits.
- **After a restart** every pane reads "no pane" until its holder calls again, and the first caller holds.
- **A holder refused on its return**, because another `brig worker open` took the Worker in the gap, ends its Session and exits with a message. The newcomer has already ended what was in the Sandbox.

### What the callers retry

- **Every Worker call is safe to send twice.** An identical repeat of the last accepted `Stuck`, `Resume`, `Declare` or `ConfirmStart` is answered the same way, as Moves and Attachments already are.
- **`brig-worker` retries by itself**, with a growing pause, on:
  - "try again";
  - a rate Refusal, after the stated wait;
  - a lost or refused connection, which arrives as `Unavailable`, or as `Unknown` or `Cancelled` with a transport error.
- **For at most 90 seconds**, so an ordinary command still ends inside the Bash tool's 2-minute default. `wait` retries until its own asked time is up.
- **It retries nothing else.**
- **`brig worker open` retries `HoldPane` for as long as it runs**, with no 90-second limit.
- A Coordinator restart for an upgrade is then invisible to a waiting Worker and costs a working one a pause.

### Recording Refusals

This follows the fold [Coordinator interface: host half](32-coordinator-interface-host-half.md) decided.

- **One row for each Worker and kind, kept for good.** A Worker has at most sixteen rows: the eleven kinds and the five connection events.
- **A row holds:** the Worker (from the port), the kind, a count, the first and last times, the seen mark, and the latest detail.
- **The latest detail** is the call's name from the fixed list, the reason, the Task when the call got that far, and the field name when there is one.
- **A row never holds a byte the Worker sent**: no path of an unknown call, no text, no token.
- **A Refusal is recorded wherever it arises**, tonic's own answers included.
- **Connection events** are rows of the same form and never raise an Alert: a connection over the cap, a handshake that ran out of time, a caller dropped by keepalive, a reset flood, an HTTP/1.1 request.
- **Not recorded:** an answer of "no longer held", an expired deadline, and every refusal on the unix socket, which is an error shown to whoever ran the command.
- **No history of earlier Refusals is kept**, and nothing about Refusals goes on a Task's panel.

### The board's count

- **The count in every view is the number of boundary rows with a Refusal the Operator has not yet seen.** "Mark all seen" clears it.
- **Loop rows, connection events and the Coordinator's own errors** show in the Refusals view and never count. A refused "open" Verdict is the loop working, and a Sandbox that slept through a keepalive is honest.
- A failed token check still raises its Alert, as [Telling the Operator](25-telling-the-operator.md) set out.

### Host-side statuses

The same kinds and statuses, with three differences.

- **No identity and no rate kinds.** The socket's file permission is the check.
- **Version stays.** After an upgrade the `brig` command can be newer than the running Coordinator, and the refusal says to restart the Coordinator.
- **The host side may know what exists.** A name that does not exist is `NotFound` and a name already taken is `AlreadyExists`.

| Case | Status |
|---|---|
| An unknown Project, Repository, Worker or Task | `NotFound` |
| A name already taken | `AlreadyExists` |
| A dependency cycle, a bad Ticket shape, text over a cap | `InvalidArgument` |
| A frozen Task, a Repository still in use, a second holder of a pane, a Decision that names an older Verdict | `FailedPrecondition` |

### Worker ports

- **`brig worker add` takes the lowest free port in a range from configuration**, `24800-24999` by default. That is below the ranges Linux (32768 to 60999) and macOS (49152 to 65535) use for outgoing connections.
- **The port is stored and stays the Worker's for its life**, because the Sandbox's network rule names it. A removed Worker's port is free again.
- **Tests set the range to `os`**, which asks the operating system, so any number of Coordinators run side by side.
- **A stored port that is taken when the Coordinator starts** does not stop it. That Worker shows on the board as "port taken", with the port number.

### Settings

Five keys in the configuration file. Every other value on this page is a constant in the code.

| Key | Default | Notes |
|---|---|---|
| `attachment_bytes` | 1 MiB | Allowed from 64 KiB to 3 MiB, so an Attachment always fits in an answer. It covers host-written Attachments too. |
| `attachments_per_claim` | 200 | |
| `worker_calls_per_minute` | 60 | Also the size of the bucket. |
| `usage_rows_per_hour` | 20,000 | From [Usage accounting](29-usage-accounting.md). |
| `worker_ports` | `24800-24999` | Or `os`. |

The "cap on any request body" setting of [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) is dropped: the upload's cap follows `attachment_bytes` and the others are fixed.

### Schema rules

For Brig's own services on both halves. The copied OpenTelemetry files are exempt.

- proto3, in packages `brig.worker.v1` and `brig.host.v1`.
- **No `map` field in any request.** This replaces the ordered-map rule of [Engineering baseline](14-engineering-baseline.md): a repeated field of entries has one encoding.
- A `oneof` only with consecutive field numbers, and never for Moves.
- Every enum has a zero value named `…_UNSPECIFIED`, which the checked conversion refuses.
- No floating-point fields, no `Any`, no well-known types, and no `bytes` in a Worker's request. Commit ids are hex strings and times are whole milliseconds.
- A removed field's number is `reserved` and never reused.
- **The protocol version is one whole number in a request header**, so it is checked before anything is decoded. It goes up on every change to the Worker half, because the strict codec makes any new field a break.
- The strict codec runs on the host half too.
- A unit test in `brig-proto` walks the generated descriptors and fails on any breach. No `buf` and no `protoc`.

### Facts found during this ticket

Two fact checks ran beside the rounds.

From the sources of tonic 0.14.11, hyper 1.13.1 and h2 0.4.21 on this machine, most of it also run on a throwaway server and client:

- **A refused unary call sends its status as response headers, not trailers.** The client accepts 16,384 bytes of them by default. A detail of 12,087 bytes arrived and 12,088 did not, and over the limit the client sees `Internal` or `Unknown` in place of the refusal.
- **Shutdown has no deadline.** Every call in flight is left to finish, and one silent connection kept `serve_with_shutdown` from returning until its peer closed it.
- **What a client sees when the server goes away** depends on timing: `Unavailable` for a refused connection, `Unknown` with "transport error" when the process exits mid-call, and sometimes `Cancelled` for the next call on the dead connection.
- **An expired deadline is `Cancelled`**, whichever side's fired. The server honours the client's `grpc-timeout` and takes the shorter of it and its own.
- **tonic's defaults switch two limits off**: concurrent streams have no limit, and the cap on resets after protocol errors is removed.
- **No timer covers a connection that never finishes the handshake**, and keepalive pings start only after it.
- **tonic's own statuses:** `OutOfRange` over the size cap; `Unimplemented` for an unknown method, an unknown service and a compression that is not switched on. It never checks the content type.
- **`SO_REUSEADDR` is set** on a listener on Linux and macOS. This machine's outgoing port range reads `32768 60999`.

From Claude Code's [tools reference](https://code.claude.com/docs/en/tools-reference.md), [prompt caching](https://code.claude.com/docs/en/prompt-caching.md) and [hooks](https://code.claude.com/docs/en/hooks.md) pages:

- **The Bash tool's timeout** is 2 minutes when the model passes none (`BASH_DEFAULT_TIMEOUT_MS`) and 10 minutes at most (`BASH_MAX_TIMEOUT_MS`).
- **A foreground command that reaches its timeout is not killed by default.** Claude Code can move it to the background, unless `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` is set.
- **A subscription sign-in gets a one-hour prompt cache** for the main conversation, so a turn every 9 minutes reads from cache.
- **`PostToolUse` fires after a tool call returns**, never during it.
- **Not documented:** whether the two timeout variables may be set in a settings file's `env` block (inferred yes), and how the model learns that a backgrounded command finished.

### Considered and dropped

- **Loop refusals as ordinary answers with an outcome field.** Two rules, two places to record.
- **A row for each Worker, call, reason and Task, folded over 10 minutes and deleted after 30 days**, and **a count of the last 24 hours.** Both were agreed in round 2 and replaced in round 3 by the host half's fold and seen mark.
- **Attachments counted for each Task.**
- **8 connections for each port.**
- **An ordered map in requests.**
- **A time limit on `HoldPane`.**
- **Always asking the operating system for a port.** A port from the outgoing range can be in use at the next start.
- **A setting for each HTTP/2 value.**
- **A limit on requests with a bad token.**
- **Answering a held `Wait` with "nothing yet" when the Coordinator stops.** It would cost a model turn that then finds nothing listening.

### Passed to other tickets

- **[Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md)**:
  - `brig-worker wait` runs longer than the Bash tool's 2-minute default, so the skill passes a timeout or `brig worker add` raises the default in the Sandbox's Claude settings.
  - A command that reaches its timeout is moved to the background and keeps running, so a `Wait` could hold with no model turn watching it.
  - Whether the skill or `brig-worker` loops on `Wait`.
  - **The check-in hook is synchronous**, so a `brig-worker check-in` that retried for 90 seconds would stall every tool call while the Coordinator is down. Whether the hook's call gives up at once is open.
  - How `brig-worker` words each kind of Refusal for the model, and its exit codes.
  - `brig worker open` retrying `HoldPane`, and exiting when it is refused on its return.
  - `brig` saying "restart the Coordinator" on a version refusal.
  - The five configuration keys, and the "port taken" standing in `brig worker list`.
- **[Writing the spec](35-writing-the-spec.md)**: the tables above as they stand.
- **Closed tickets amended**, each with a comment: [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md), [Worker provisioning](10-worker-provisioning.md), [Board](11-board.md), [Engineering baseline](14-engineering-baseline.md), [Usage accounting](29-usage-accounting.md), [Usage export trial](30-usage-export-trial.md), [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md), [Coordinator interface: host half](32-coordinator-interface-host-half.md).

## Comments

- **From [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md).** Three points this ticket passed on are settled. `brig-worker check-in` is an exception to the retry rule: one try with a 2-second deadline, never retried, and no new try for 30 seconds after a failure; the hook's entry has a 5-second limit. `brig-worker wait` holds for 100 seconds by default, so it ends inside the Bash tool's 2-minute default, and the skill asks for 540 seconds with a 10-minute Bash timeout. `brig worker add` changes no timeout in the Sandbox's Claude settings.

- **From [Spec open points](39-spec-open-points.md)**, settled on 2026-12-29. The five remaining settings are `alert_command`, `browser_command`, `silent_after_minutes` (at least 10), `fold_ended_after_days` (at least 1) and `linear_workspace`. `brig-worker` pauses 1, 2, 4 and 8 seconds between retries and then 15 seconds each time. A release does take a reason, as the caps table said.
