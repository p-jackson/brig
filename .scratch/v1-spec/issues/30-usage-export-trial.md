# Usage export trial

Type: task
Status: resolved
Blocked by: 29

## Question

[Usage accounting](29-usage-accounting.md) decided that Usage arrives as Claude Code's own export on the Worker's port ([ADR](../../../docs/adr/0011-usage-arrives-as-claude-codes-export-on-the-worker-port.md)): the request events only, as OpenTelemetry's logs service over gRPC, with the Worker's token, switched on by the `env` block of the Sandbox's Claude settings file. [Usage trial](27-usage-trial.md) proved the export, but over `http/protobuf`, to a plain listener, with both exporters on and no token. [gRPC trial](28-grpc-trial.md) proved the hardened tonic listener, but with our own client. The two have not met. Create one throwaway Sandbox, point Claude Code's exporter at a hardened listener on the host, record what happened, and remove the Sandbox.

Creating a Sandbox and adding a network rule change sbx state on the Operator's machine, and Sessions spend the Operator's subscription, so the Operator approves the plan before it runs, as for [the sbx trial](15-sbx-trial.md).

The listener is the tonic probe at [../prototypes/tonic-probe/](../prototypes/tonic-probe/) with the limits [gRPC trial](28-grpc-trial.md) used (a keepalive ping every 30 s with a 20 s timeout, at most 8 concurrent streams, at most 32 resets after protocol errors, 65,535-byte windows, at most 8 connections) and the token check ahead of all routing. It gains OpenTelemetry's logs service as one more service with a size cap of its own and a lenient decoder. The decoding of events can be taken from the listener at [../prototypes/usage-trial/listener/](../prototypes/usage-trial/listener/).

Switching it on:

- Whether the five variables in the settings file's `env` block are enough: `CLAUDE_CODE_ENABLE_TELEMETRY=1`, `OTEL_LOGS_EXPORTER=otlp`, `OTEL_EXPORTER_OTLP_PROTOCOL=grpc`, `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_EXPORTER_OTLP_HEADERS`. In particular that the logs exporter works with no metrics exporter set, and that nothing but Claude Code exports.
- Whether a change to the block takes effect at the next Session with no new Sandbox.

The token:

- Whether `OTEL_EXPORTER_OTLP_HEADERS` puts the Worker's token on every export, under which header name, and whether it can be the same `authorization` header `brig-worker` sends.
- What the exporter does when the token is refused: whether it retries, how often, and whether anything shows in the Session or reaches the model.

The hardened listener:

- Whether the gRPC export works on the direct path with the limits on, and which path it takes with sbx's proxy variables set.
- How many connections the exporter holds and for how long, against the cap of 8 that `brig-worker`'s own calls share. Whether its connection outlives the keepalive between two sends, and whether an idle Session sends anything.
- Whether the exporter compresses its exports, and if it does, what the size cap then measures.
- What the exporter does with each refusal the listener can give: over the size cap, over a rate limit, `Unimplemented` for a metrics or traces export. Whether a refused export is sent again.

The Coordinator being down:

- A Session started while the listener is down, and a listener stopped for 1 minute and for 10 minutes in the middle of a Session. What arrives once it is back, what is lost, and whether anything arrives twice (the request id tells).
- Whether any of it shows in the Session or reaches the model.

Size and content, over one long run (a stand-in `/brig-work` with the built-in reviews and several subagents, long enough for a hundred requests or more):

- The largest export and the number of records in it, so that the size cap can be set.
- What the events Brig drops carry with `OTEL_LOG_TOOL_DETAILS` and `OTEL_LOG_USER_PROMPTS` unset, in particular whether prompt text, answers or tool inputs are in the body at all.
- Which characters the label fields use in practice: `model` (a suffix such as `[1m]`), `effort`, `query_source`, `skill.name` and `agent.name`. [Usage accounting](29-usage-accounting.md) allows letters, digits and `- _ . : / [ ]`, at most 64 characters.
- Whether every request event carries the fields a row needs, and what the ones without `effort` are.
- From an event's own time to its arrival, as measured over `http/protobuf` in [Usage trial](27-usage-trial.md).

The message types:

- Build the service from the OpenTelemetry `.proto` files copied into the probe and generated with prost, as `brig-proto` generates Brig's own. Say whether anything stood in the way, and what the published crate would bring in instead.

If the gRPC export cannot be made to work against the hardened listener, say which check failed and whether a setting fixes it. The fallback is a second port for each Worker that takes the `http/protobuf` export, which already worked.

Not part of this trial: the table, the board's Usage section, the CSV export, and tying a request to a Stage.

## Answer

**The gRPC export works against the hardened listener, with every limit on and no setting changed. The door [Usage accounting](29-usage-accounting.md) chose stands, and the `http/protobuf` fallback is not needed.** One thing is worse than was assumed: the exporter never sends anything twice, so whatever is refused, or sent while the Coordinator is down, is lost without a sign in the Session.

Run on 2026-12-28, from 22:59 to 00:16, against sbx v0.57.0 and Claude Code 2.1.358 on Linux x86_64, with one throwaway Sandbox, `brig-export-trial` (claude, no workspace, no kit, 2 CPUs, 4 GiB), and one network rule scoped to it. Eleven Sessions ran under the Operator's subscription sign-in, ten on Sonnet 5.6 and one on Fable 5.2. The listener decoded 62 exports holding 783 records, 167 of them request events. The rows it took carry a list-price estimate of $2.13 in all. Everything below was observed unless marked. The patch, the scripts, the listener's log and the received data are in [../prototypes/usage-export-trial/](../prototypes/usage-export-trial/), with the Operator's email, the account ids and the token replaced.

**Switching it on**

- **The five variables in the settings file's `env` block are enough.** `CLAUDE_CODE_ENABLE_TELEMETRY=1`, `OTEL_LOGS_EXPORTER=otlp`, `OTEL_EXPORTER_OTLP_PROTOCOL=grpc`, `OTEL_EXPORTER_OTLP_ENDPOINT=http://host.docker.internal:<port>` and `OTEL_EXPORTER_OTLP_HEADERS=authorization=Bearer <token>`. A Session with none of them sent nothing.
- **The logs exporter works with no metrics exporter set.** No metrics or traces export was attempted in any Session that had only the five.
- **A change to the block takes effect at the next Session, in the same Sandbox.** The block was rewritten five times.
- **Nothing but Claude Code exports.** Of the 83 calls the port received, 74 came from Claude Code's exporter and 9 from the probe's client. The Sandbox was stopped and started twice and its own `dockerd` sent nothing, as expected with no kit variables.
- The stock settings file has no `env` block.

**The token**

- **`OTEL_EXPORTER_OTLP_HEADERS` puts the token on every export, as the same `authorization: Bearer <token>` header `brig-worker` would send.** It passed the check that the probe client's calls passed on the same port.
- **A refused token is refused once per batch and never sent again.** A Session of three prompts with a wrong token made five exports: one at start-up, one after each prompt and one at exit. Each got `Unauthenticated`, and the service read none of the body. Under load a batch goes every 5 seconds, so a stale token could add up to 720 refusals an hour.
- The connection stays open after a refusal.
- **Nothing shows in the Session and nothing reaches the model.** The screen showed nothing, the transcript holds nothing, and Claude, asked, had been shown no error. The errors are in the debug file only, which exists because the trial started each Session with `--debug-file`.

**The hardened listener**

- **Every export was HTTP/2, uncompressed, with a 10-second deadline**, and carried `:authority` `host.docker.internal:47931`. The keepalive, the stream cap, the reset cap, the 65,535-byte windows and the connection cap were all on.
- **The exporter reaches the port through sbx's forward proxy, not on the transparent path.** sbx's log counted the exporter's 15 connections as `forward-bypass` and the probe client's 9 as `transparent`. While the listener was down, the debug file said "The proxy answered gRPC with status 502" for each of 53 failed attempts. The listener cannot tell the two paths apart: both arrive from `127.0.0.1` with the same `:authority`, and the keepalive pings are answered by the exporter itself. That it is an HTTP `CONNECT` tunnel is inferred.
- **One connection for each Session, held for the Session's whole life.**
  - It stayed open through 35 idle minutes, answered every ping, and carried the next export at once.
  - It closes within 0.2 seconds of the Session ending.
  - After a listener restart the exporter opens a new one for its next export.
- **`brig-worker`'s kind of calls work beside it.** `NextTask`, a 1 MiB Attachment and a 60-second hold ran on the same port while the exporter's connection was open. Three connections were open at most, against the cap of 8.
- **An idle Session sends no request event.** One `retention_sweep` event (1,174 bytes) arrived 20 minutes into the long idle.
- **Every Session sends at start-up.** The first export holds about 25 start-up events, 22 to 23 kB, and one request event: Claude Code's quota check. So a Session that is never given a prompt still makes one row.
- **Compression is off unless asked for.** With `OTEL_EXPORTER_OTLP_COMPRESSION=gzip` in the block, Claude Code compressed its exports and the listener, built without gzip, refused each with `Unimplemented` before reading it. So the size cap always measures the uncompressed message, and a Worker that sets the variable only loses its own Usage.

What the exporter did with each refusal:

| The listener's answer | What the exporter did | In the Session |
| --- | --- | --- |
| `Unauthenticated` (wrong token) | dropped the batch, carried on | nothing |
| `OutOfRange` (a 9,222-byte export against a 2,000-byte cap) | dropped the batch, carried on | nothing |
| `ResourceExhausted` (standing in for a rate limit) | dropped the batch, carried on | nothing |
| `Unavailable` | dropped the batch, carried on | nothing |
| `Internal` | dropped the batch, carried on | nothing |
| `Unimplemented` for a gzip export | dropped the batch, carried on | nothing |
| `Unimplemented` for a metrics export | sent its next metrics export 60 seconds later; whether that repeats the refused figures was not looked at | nothing |
| Success with a partial-success note | treated it as success; not even the debug file mentions it | nothing |

- **No refused export was sent again**, in 12 refused logs exports. The request ids of the refused batches never arrived later.
- **A Worker that switches the metrics exporter on** opens a second connection and gets `Unimplemented` once a minute. The logs export is not disturbed.
- The refusal's message text ends up in the debug file inside the Sandbox, the size cap's value included.

**The Coordinator being down**

One Session, with the listener stopped three times. The requests in the Session's transcript were then set against the request ids that arrived.

| The listener was down | Prompts sent meanwhile | The exporter reconnected | What arrived |
| --- | --- | --- | --- |
| from before the Session started, for 32 seconds | 1 | 1.8 s after it came up | the start-up events and the prompt's request were lost; a prompt 8 s after it came up arrived |
| for 53 seconds | 2 | 3.0 s after | both lost; a prompt 8 s after arrived |
| for 9 minutes 51 seconds | 3 | **43.5 s after** | all three lost, **and so was a prompt 8 s after it came up**; one 44 s after arrived |

- **Everything produced while the listener is down is lost.** Nothing came late and nothing came twice: 7 of the Session's 14 transcript requests arrived, each once.
- **After a long outage the loss runs on until the exporter reconnects.** It waits longer between attempts the longer the listener has been gone. The longest wait this can reach was not measured.
- **Nothing shows in the Session or reaches the model.** The debug file alone records `UNAVAILABLE: No connection established`.

**Size and content**

The long run was `/brig-work long`: four `Explore` subagents, one subagent of a type of our own, twenty-eight single tool calls, `/code-review low`, `/security-review` and the interface review skill. It made 101 requests in 1 minute 35 seconds.

- **The largest export was 71,376 bytes with 66 records**, 21 of them request events, sent while the four subagents ran. Across the trial the median export was 9.2 kB with 9 records.
- **One record is about 1 kB.** The median was 950 bytes and the largest, a request event, 1,315.
- A bound for one export, inferred and not provoked: the exporter library sends at most 512 records in a batch by default, which at 1.3 kB each is about 0.67 MB.
- **No prompt text, answer or tool input is in the export at all** with `OTEL_LOG_TOOL_DETAILS` and `OTEL_LOG_USER_PROMPTS` unset. Three marker strings were planted in a prompt, in the Bash command it asked for and in the answer; none appears in the received data, and neither does any file name or command of the long run.
  - A prompt event carries `<REDACTED>` and the prompt's length.
  - An answer event carries `<REDACTED>` and the answer's length.
  - A tool event carries the tool's name, the sizes of its input and result, its duration and the permission decision.
  - A skill event says `custom_skill` in place of the skill's name.
- **Fourteen kinds of event arrived**: the request event, and prompt, answer, tool decision, tool result, skill, subagent, hook (three kinds), plugin, MCP connection, settings and retention events.
- **Every record carries the Operator's email, the organisation id, two account ids and an anonymous user id.** A plan name (`anthropic.plan`, here `max`) is on every record too, which [Usage trial](27-usage-trial.md) did not list.
- **Every one of the 167 request events has the fields a row needs**: its time, the Session id, the request id, `model`, `speed`, `query_source`, the four token counts, the duration and the estimate, the numbers as integers. The checked conversion made a row from each and dropped none.
- **The 7 without `effort` are the quota checks**, one at the start of each Session whose first export arrived.
- **From an event's own time to its arrival**: 3.3 seconds at the median and 5.0 at most.
- **The rows agree with the transcripts.** Of the 137 requests in the eleven Sessions' transcripts, 121 arrived, each once, and all four token counts agree for every one. The other 16 belong to the Session with no export, the two that were refused whole, and the refused and lost batches above.

The label values seen:

| Field | Values | Longest |
| --- | --- | --- |
| `model` | `claude-sonnet-5-6`, `claude-fable-5-2`, `claude-haiku-5-5`, `claude-haiku-4-5-20251001` | 25 |
| `effort` | `low`, `medium`, `high` | 6 |
| `speed` | `normal` | 6 |
| `query_source` | `repl_main_thread`, `agent:builtin:Explore`, `agent:builtin:general-purpose`, `agent:custom`, `prompt_suggestion`, `generate_session_title`, `quota_check` | 29 |
| `skill.name` | `brig-work`, `code-review`, `security-review`, `brig-review-interface` | 21 |
| `agent.name` | `Explore`, `general-purpose`, `custom` | 15 |

- **Every value fits the rule** (letters, digits and `- _ . : / [ ]`, at most 64 characters). The only other characters seen were `-`, `_` and `:`.
- **No square bracket was seen.** A Session started with `--model sonnet[1m]` reported `claude-sonnet-5-6`; the window is a separate field, `context_window_size`, and was 1,000,000 with and without the suffix.
- **A subagent type of our own arrives as `custom`**, not by its name, in `agent.name`, and as `agent:custom` in `query_source`, which `/code-review` also uses.
- The requests of `/code-review low` carry `effort` `low`. The default model in a Sandbox is Fable 5.2 at `medium`.

**The message types**

- **The service builds from the upstream `.proto` files with nothing in the way.** Four files (logs service, logs, common, resource; OpenTelemetry protocol v1.10.0) were copied beside Brig's own and generated with `protox` and `tonic-prost-build`, in a second run so that they keep tonic's ordinary codec and not the strict one. No `protoc` is needed.
- **The published `opentelemetry-proto` crate would add 8 crates to a graph of 55**, `opentelemetry` and `opentelemetry_sdk` among them, and switch on tonic's client `channel` feature in the Coordinator. Its generated code is otherwise the same.
- The files were taken from the copy that crate ships. Brig would take them from the upstream repository at a tag. They are Apache-2.0.
- The service was mounted as a third service on the Worker port by path, behind the token layer, with its own decode cap, as the Attachment upload is.

**Ending a Session**

- A prompt was answered and `pkill -TERM` followed 3.5 seconds later, before the 5-second batch was due. The request's event arrived 0.17 seconds after the `pkill`. The gentle first step of [Provisioning leftovers](26-provisioning-leftovers.md) does send the last events.

**Seen along the way**

- **`/effort high` typed in a Session wrote `modelSettings.<model>.effortLevel` into the Sandbox's Claude settings file**, as a default for later Sessions. `brig-worker`'s reset does not touch that file, so an effort level chosen in one Task's Session carries into the next.
- `sbx create ... claude` attached a kit-sourced policy with 8 network rules, as [gRPC trial](28-grpc-trial.md) saw. It went away with the Sandbox.

**What this means**

- [The ADR](../../../docs/adr/0011-usage-arrives-as-claude-codes-export-on-the-worker-port.md)'s open claim is closed, and its last consequence is reworded to say so.
- **Any refusal of an export is a silent loss of Usage**, so the Coordinator should refuse an export only for the token and the size cap. [Usage accounting](29-usage-accounting.md) already answers a decoded export with success whatever it drops, which the trial shows to be the only answer that loses nothing more. The request rate limit of a Worker port has to leave exports alone or sit well above one every 5 seconds.
- **Which status a refused export gets changes nothing for the exporter.** It treats them all alike.
- **The size cap can be 1 MiB.** That is fourteen times the largest export seen and above the inferred bound of 0.67 MB. This is a starting point, not a decision; the cap belongs to the interface.
- **The loss while the Coordinator is down is the whole outage and up to the next reconnect after it.** [Usage accounting](29-usage-accounting.md) accepted this loss before it was measured. Nothing in the Session or on the Worker's side shows it, so the only place it can be seen is the Coordinator's own record of when it was running.
- **The Refusals view will see repeats**: a stale token gives one refusal per batch, and a Worker that switches metrics on gives one a minute.
- The square brackets in the label rule cost nothing and were not needed by anything seen.

**Passed to other tickets**

- **[Usage accounting](29-usage-accounting.md)**, **[Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)**, **[Worker provisioning](10-worker-provisioning.md)**, **[Board](11-board.md)**, **[Engineering baseline](14-engineering-baseline.md)** and **[Sandbox reuse](16-sandbox-reuse.md)** (resolved, comments added).
- **[Coordinator interface: Worker half](31-coordinator-interface-worker-half.md)**, **[Coordinator interface: host half](32-coordinator-interface-host-half.md)**, **[Interface limits and refusals](33-interface-limits-and-refusals.md)**, **[Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md)** and **[Writing the spec](35-writing-the-spec.md)** (new, created at the Operator's direction when this ticket closed). They take over everything the map held under "Not yet specified", this trial's additions included.

**Changes from the plan**

- Eleven Sessions, not "about ten". The effort labels came from one Session started at `--effort low` and switched with `/effort high`, and the default model's from the long-idle Session, so the label checks took two Sessions and not three.
- The long run took 1 minute 35 seconds and the whole trial 1 hour 17 minutes, not 1 hour 50.
- An `Internal` refusal was added to check F, and a second prompt after each outage to check G.
- The end-of-Session check in C came too late to show anything, because the batch had already gone. It was run again at the end of the refusals Session with a 3.5-second gap.
- Only three lines of sbx's policy log were kept; the Sandbox was removed before the whole log was saved.
- Nothing ran ahead of the Operator's approval.

**Cleanup and what is left**

`brig-export-trial` and its rule are removed, and the listener and the tmux server are stopped. `sbx ls` is empty, `sbx secret ls` shows the Operator's `anthropic` secret only, and `sbx policy ls` shows the two defaults only, as before the trial. No secret was stored, no setting changed and the daemon was not restarted. Left: build output, the npm packages and the copied transcripts in the session scratchpad, and the images in sbx's cache.

**Not tested**

macOS. An export above 66 records, and the 512-record bound. The size of records with `OTEL_LOG_TOOL_DETAILS` or `OTEL_LOG_USER_PROMPTS` switched on by a Worker. Fast mode, a plugin's skill, an MCP server, and a model name with a bracket suffix. An outage longer than 10 minutes, and the longest wait before a reconnect. The host sleeping. More than one Sandbox exporting at once, and the connection cap being reached with an exporter connected. An idle of hours. Compaction and a resumed Session.

## Comments

### 2026-12-28: trial plan (approved by the Operator as written)

Host state read before planning (nothing changed): sbx v0.57.0. No Sandbox exists. One global `anthropic` secret (the Operator's sign-in). Policy: the two defaults, no Sandbox-scoped rule. Port 47931 is free. Claude Code is 2.1.358 on the host. Rust 1.100.1 with the `x86_64-unknown-linux-musl` target, `tmux`, `jq` and Node 25 are on the host.

**Prepared so far, outside sbx and with no Session**

Everything is under [../prototypes/usage-export-trial/](../prototypes/usage-export-trial/); the build is in the session scratchpad.

- **The listener.** A copy of the tonic probe with [gRPC trial](28-grpc-trial.md)'s patch, plus OpenTelemetry's logs service mounted on the Worker port as a third service: behind the same token layer, with a size cap of its own (4 MiB unless set), decoded by tonic's ordinary prost codec and then put through a checked conversion that makes a row from a request event or names the field that failed. For the trial it also writes every export out in full, and a file switches its answer between success, a partial success, `ResourceExhausted`, `Unavailable` and `Internal`. The changes are kept as `probe.patch`.
- **The message types.** Generated from four upstream `.proto` files (logs service, logs, common, resource; OpenTelemetry protocol v1.10.0, taken from the copy the `opentelemetry-proto` crate ships) with `protox` and `tonic-prost-build`, in a second run beside Brig's own so that they do not get the strict codec. Nothing stood in the way and no `protoc` is needed. The published crate would instead add 8 crates to a graph of 55, `opentelemetry` and `opentelemetry_sdk` among them, and switch on tonic's client `channel` feature in the Coordinator.
- **Loopback rehearsal with the probe's own client.** An export with the token is taken; no token and a wrong token get `Unauthenticated` with no byte of the body read; an export over the cap gets `OutOfRange`; a metrics or traces export gets `Unimplemented`; and `NextTask` and a 1 MiB Attachment still work on the same port.
- **Loopback rehearsal with the exporter library alone.** Claude Code's exports name their sender as `OTel-OTLP-Exporter-JavaScript/0.300.0`. That library, installed from npm and driven by the same environment variables with no Claude Code involved, showed what to expect. None of it counts as a finding until the real exporter has done it from a Sandbox.
  - `OTEL_EXPORTER_OTLP_HEADERS=authorization=Bearer <token>` arrives as the `authorization` header the probe's client sends, and passes the same check. Written as `Authorization=...` it arrives the same.
  - One connection, kept for the life of the process, one export every 5 to 6 seconds while there is something to send.
  - **Nothing is ever sent again.** Its gRPC transport reports every error as final, so the retry code it has for HTTP never runs. Records refused with `ResourceExhausted`, `OutOfRange` or `Unauthenticated` were lost, and so was everything produced while the listener was down for 15 seconds. Nothing arrived twice.
  - With `OTEL_EXPORTER_OTLP_COMPRESSION=gzip` the export is compressed and the listener, built without gzip, refuses it with `Unimplemented` before reading the body.

**What gets created**

- In sbx: one Sandbox, `brig-export-trial` (`sbx create --name brig-export-trial --memory 4g --cpus 2 --skills off claude`: no workspace, no kit), and one network rule scoped to it, `localhost:47931`. No secret is stored, no setting is changed, no global rule is added, and no kit is built, so no `sbx-kit-builder` appears.
- Copied into the Sandbox with `sbx cp`: the two stand-in skills (`brig-work`, `brig-review-interface`) into `~/.claude/skills`, one subagent type of our own (`brig-scout`) into `~/.claude/agents`, the probe's static client into `/tmp`, and a script that makes a small git repository for the reviews to read.
- Written into the Sandbox's `~/.claude/settings.json`: the `env` block's telemetry keys, by `scripts/env-block.sh`, which leaves every other key alone. It is rewritten between Sessions as the checks below say.
- On the host: the listener on `127.0.0.1:47931`, with the limits [gRPC trial](28-grpc-trial.md) used, stopped and started by pid as the checks need. A private tmux server (`tmux -L brig-export-trial`) holds the Sessions; herdr is not involved. The token is a random throwaway, replaced in the kept data.
- On the Operator's Claude subscription: about ten Sessions. One long run of the stand-in `/brig-work` (four `Explore` subagents, one `brig-scout`, twenty-eight single tool calls, `/code-review low`, `/security-review` and the interface review), meant to pass a hundred requests. About thirty one-line prompts beside it. Everything runs on Sonnet except three one-line Sessions that exist only to show label values: the default model, `sonnet[1m]`, and Sonnet at `--effort low` and `high`. Roughly three times what [Usage trial](27-usage-trial.md) spent, whose list-price estimate came to $1.35.
- Every Session is started with `--debug-file`, which is where Claude Code reports export failures.
- In this repo: this ticket's answer, and under `prototypes/usage-export-trial/` the patch, the scripts, the skills, the listener's log and what it received, with the Operator's email, the account ids and the token replaced.

**Checks**

- A. Switching on. A Session with no telemetry keys in the block: nothing should arrive. Then the five variables and a new Session in the same Sandbox: the export should arrive. Over the whole trial, and across one stop and start of the Sandbox: whether anything but Claude Code's exporter ever calls the port, and whether a metrics or traces export is ever attempted.
- B. The token and the path. The `authorization` header as it arrives and whether it passes the check `brig-worker`'s calls pass. The `:authority` each export carries, which tells the direct path from the proxy. Whether the export is compressed.
- C. Connections. After the first prompt, six idle minutes: how many connections the exporter holds, whether the one it has answers twelve keepalive pings, and whether an idle Session sends anything. During them, the probe's client inside the Sandbox makes `brig-worker`'s kind of calls on the same port: `NextTask`, a 1 MiB Attachment and a 60-second hold. The Session is then ended the way [Provisioning leftovers](26-provisioning-leftovers.md) decided, to see the last events arrive.
- D. A refused token. The block is rewritten with a wrong token and a new Session sends three prompts over two minutes. How many exports are refused, whether any is sent again, and whether anything shows on the screen, in the transcript or only in the debug file.
- E. What a Worker could switch on. One Session with `OTEL_METRICS_EXPORTER=otlp` added: what `Unimplemented` does to the metrics export every 60 seconds, and whether the logs still arrive. One with `OTEL_EXPORTER_OTLP_COMPRESSION=gzip`: whether Claude Code honours it, and what the listener then answers.
- F. Refusals, in one Session with a prompt under each: over a rate limit (`ResourceExhausted`), `Unavailable`, over the size cap (the listener restarted with a 2,000-byte cap, `OutOfRange`), and a partial success. For each, whether the refused records ever arrive once the listener answers normally again, and whether anything shows in the Session.
- G. The Coordinator being down. A Session started while the listener is stopped, with a prompt, and the listener started 30 seconds later. Then the listener stopped for 1 minute and for 10 minutes in the middle of the Session, with prompts during each. Afterwards the request ids that arrived are set against the request ids in the Session's transcript: what was lost, what came late, and whether anything came twice.
- H. The long run. `/brig-work long`, then one plain prompt. The largest export and its number of records. Every kind of event that arrived and what each carries: the first prompt, its Bash command and its answer each hold a marker string, and the received data is searched for all three. The values of `model`, `effort`, `query_source`, `skill.name` and `agent.name` against the allowed characters and the 64-character limit. Whether every request event has the fields a row needs, and what the ones without `effort` are. From each event's own time to its arrival. The token sums of the rows against the transcripts.
- I. Labels elsewhere. The three one-line Sessions named above, for the `model` and `effort` values they produce.
- J. A long idle, last. One Session left untouched for 35 minutes and then given a prompt: whether the exporter's connection is still open after half an hour, and what the next export does if it is not.

About 1 hour 50 minutes in all, of which J is 37.

**If the export does not reach the hardened listener**

The listener is restarted on the same port with one limit removed at a time (the windows, the stream cap, the reset cap, the keepalive, the connection cap) until the one that stops it is found. The `http/protobuf` fallback is not run again; [Usage trial](27-usage-trial.md) already proved it.

**Cleanup**

`sbx rm --force brig-export-trial` (removes its rule), the listener stopped by pid, the tmux server stopped. Then `sbx ls`, `sbx secret ls` and `sbx policy ls` are compared with the state above. Left behind: build output, the npm packages and copied transcripts in the session scratchpad, and the images in sbx's cache.

**Stop conditions**

Stop and report instead of working around it if: anything would need a daemon restart, a global setting, a global policy rule or a stored secret; another session's Sandbox appears and would be affected; or Claude inside the Sandbox asks for anything beyond the stand-in prompts.

### 2026-12-29: from Interface limits and refusals

From [Interface limits and refusals](33-interface-limits-and-refusals.md). An export is now refused for three causes, not two: the token, the size cap of 1 MiB, and a bucket of its own of 20 at once and then one a second, five times the rate the trial saw. The repeats the trial foresaw fold into one row for each Worker and kind, so a stale token is one row with a count.
