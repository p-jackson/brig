# Usage trial

Type: task
Status: resolved

## Question

Every Worker runs on the Operator's one Claude subscription, and nothing in the map says where the tokens go. The account page shows only a total against the plan's limits. `/usage` in Claude Code breaks recent usage down by skill and subagent, but from the session history of the machine it runs on, so on the host it should show nothing of a Worker's Sessions.

Claude Code can export OpenTelemetry metrics and events ([monitoring docs](https://code.claude.com/docs/en/monitoring-usage)). Its token counter, `claude_code.token.usage`, is documented as carrying `skill.name`, `agent.name`, `query_source`, `model` and `session.id`. If that reaches the host from a Sandbox, Brig never counts tokens itself: it switches the export on, receives it, and ties it to a Task. All of this is from the documentation; nothing was run. Check the facts below with one throwaway Sandbox and a small host listener, record what happened, and remove the Sandbox.

Creating a Sandbox and adding a network rule change sbx state on the Operator's machine, so the Operator approves the plan before it runs, as for [the sbx trial](15-sbx-trial.md).

This ticket checks facts only. Whether token usage is in v1, and in what shape, is decided after it (see "Usage accounting" under "Not yet specified" in the [map](../map.md)).

The export:

- Whether a Session signed in with a Claude subscription, not an API key, exports anything with `CLAUDE_CODE_ENABLE_TELEMETRY=1` and an OTLP exporter set. The docs do not say.
- Whether environment variables set by a kit are enough to switch it on. The docs say repository-level settings files ignore the exporter variables; confirm a kit's environment is not treated the same way.
- Whether OTLP over `http/protobuf` reaches a host listener through a kit's per-port rule, on the direct path and through the proxy. For the record, whether the `grpc` protocol does too.
- How often the counters are sent, and what is lost when a Session is ended from the host between two sends, by each of the two methods in [Provisioning leftovers](26-provisioning-leftovers.md).

What arrives:

- The attributes on `claude_code.token.usage` as received, against the documented list.
- What `skill.name` says during a run of a kit-bundled skill that itself starts a built-in review (`/code-review`, `/security-review`) and a second kit-bundled skill: the outer skill's name, the inner one's, or nothing. The same for the subagents each starts, with `agent.name` and `query_source`.
- Whether names arrive as written or as `custom`, with and without `OTEL_LOG_TOOL_DETAILS=1`.
- Whether a Worker name set through `OTEL_RESOURCE_ATTRIBUTES` arrives on every data point.
- Whether the events (`claude_code.api_request`, `claude_code.skill_activated`) arrive beside the counters, and which of the attributes above each carries. An event has a time per request; a counter only has the time it was sent.
- For the record, what the cost counter says under a subscription sign-in. The docs call the figure a list-price estimate there.

Tying it to a Task:

- What `session.id` is across two `sbx run`s in one Sandbox, and across `/clear` inside one.
- Whether `brig-worker`, run from the Session's Bash tool, can learn the Session's id, so that it could report it with a claim.
- Whether the Worker name and the time of each request are enough without it: one Worker runs one Session at a time, and the Coordinator records when a Task was claimed and when each Stage move arrived.

For the record, not checks that decide anything:

- What `/usage` shows inside the Sandbox, and that the host's `/usage` shows nothing of the Worker's Sessions.
- Whether the Session transcripts inside the Sandbox carry token counts per request, as a route that needs no export.

Not part of this trial: choosing a collector or a store, a board view, or acting on the numbers (limits, pausing Workers).

Facts from closed tickets that bear on this:

- A kit can set environment variables and add a per-port `localhost` rule that is limited to its Sandbox ([sbx trial](15-sbx-trial.md)). A variable set this way is readable inside the Sandbox.
- Both the proxy and the direct path carry a binary POST intact; the proxy buffers streamed responses and rewrites some headers ([Wire protocol trial](21-wire-protocol-trial.md)).
- Every newly claimed Task is worked by a new Session ([Sandbox reuse](16-sandbox-reuse.md)).
- Reviews are Claude Code's built-ins plus one interface review skill, all started from `/brig-work` ([Factory loop](07-factory-loop.md)). So a split of review against implementation depends on the `skill.name` check above, and a split of plan against implement cannot come from skill names at all: it needs the Stage moves.
- Workers are not trusted, and each reaches only its own Coordinator port ([Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md)). Numbers a Worker sends are Worker-written: good for accounting, not for enforcing anything. A receiver in the Coordinator is one more thing a Worker may send it.

## Answer

Run on 2026-12-28 against sbx v0.57.0 and Claude Code 2.1.358, with one throwaway Sandbox, `brig-usage-trial` (claude, no workspace, one local kit), and a host listener that decoded every export. Sessions ran on Sonnet 5.6 under the Operator's subscription sign-in. Seven Sessions exported, and two more exported nothing by design. The listener received 219 counter data points and 442 events. Everything below was observed unless marked. The listener, the kit, the scripts and the received data are kept at [../prototypes/usage-trial/](../prototypes/usage-trial/).

**The export works, and Brig would not have to count tokens itself.** Across the 50 main-thread and subagent requests of the seven exporting Sessions, the exported per-request events and the transcripts inside the Sandbox agree to the token. So do the exported counters, except for the one prompt lost to `sbx stop`. One expectation in the question is wrong: `skill.name` does not cover a whole `/brig-work` run. Which parts of this Brig uses is for "Usage accounting" in the [map](../map.md).

**Switching it on**

- **A Session signed in with the subscription exports.** The banner says "Claude subscription", and counters and events arrive.
- **A kit's Dockerfile `ENV` lines are enough.** The five lines (`CLAUDE_CODE_ENABLE_TELEMETRY=1`, both exporters `otlp`, `http/protobuf`, the endpoint) switched it on with no settings file involved. A kit's environment is not treated like a repository's settings file.
- **Those variables reach every process in the Sandbox, and the Sandbox's own `dockerd` and `containerd` act on them.** Each time the Sandbox started, both sent their traces to the same endpoint (six exports in the trial), carrying the `brig.worker` name. A receiver set up this way gets exports that are not Claude Code's.
- **The `env` block of the Sandbox's user-level `~/.claude/settings.json` works by itself.** With the kit's variables removed from the process, nothing arrived without the block and the full export arrived with it, the Worker name taken from the block. Only Claude Code reads that file, and [Provisioning trial](22-provisioning-trial.md) already has `brig worker add` merging into it.
- `sbx run -e` adds or replaces a variable for one Session. It replaced the kit's protocol and endpoint, and added `OTEL_LOG_TOOL_DETAILS`.

**The path**

- **Claude Code's exporter takes the direct path by itself**, with sbx's proxy variables set as they are in every Sandbox. The listener saw `Host: host.docker.internal:47921`, HTTP/1.1, `application/x-protobuf`, through the kit's per-port rule.
- It does not use the proxy at all. Given an endpoint only the proxy could carry (`http://localhost:47921`), nothing arrived, and the Session ran normally with no visible error.
- The proxy path does carry OTLP: `curl` through the proxy and the Go exporter in `dockerd` both reached the listener with their bodies intact.
- The `grpc` protocol arrives too, counters and events, on its own port and rule.

**Timing, and ending a Session**

- Events are sent every 5 seconds. From an event's own time to its arrival was 4.5 seconds at the median and 5.1 at most.
- Counters are sent every 60 seconds, counted from the start of the Claude process, and only when there is something to send. Each send holds what was added since the last one.
- The Sandbox's clock was within 0.1 seconds of the host's, before and after a stop and start.

| How the Session ended | Counters not yet sent | Events |
| --- | --- | --- |
| `/exit` | sent at once | sent at once |
| `sbx exec <sandbox> pkill -TERM -x claude`, 10 s after an answer | **sent within 0.2 s** | already there |
| `sbx stop <sandbox>`, 10 s after an answer | **lost**: everything since the last 60-second send, here the whole last prompt | already there |
| `pkill` in the middle of a long answer | the other counters were sent; the request that was cut off is nowhere | the request that was cut off is nowhere |

- So `pkill` loses nothing for finished requests, and `sbx stop` loses up to 60 seconds of counters. With `sbx stop` an event from the last 5 seconds would be lost too (inferred; the stop came after the events had gone).
- A request cut off mid-answer is in neither the counters, the events nor the transcript, although its tokens were spent.

**What arrives**

- On `claude_code.token.usage`: `type` (`input`, `output`, `cacheRead`, `cacheCreation`), `model`, `query_source`, `effort`, and `skill.name` and `agent.name` where they apply, as documented. Also `canonical_model`, which is not documented. `speed` and the plugin and MCP attributes never appeared; nothing in the trial would have set them. `claude_code.cost.usage` carries the same labels.
- On every data point and every event: `session.id`, `terminal.type`, two undocumented ones (`anthropic.provider`, `anthropic.custom_base_url`), and **the Operator's `user.email`, `organization.id`, `user.account_uuid` and `user.account_id`**. The kept data has these replaced.
- **The Worker name from `OTEL_RESOURCE_ATTRIBUTES` is on all 219 data points and all 442 events**, both as an attribute and on the resource.
- `query_source` on the counters is one of `main`, `subagent` and `auxiliary`. On the events it is finer: `repl_main_thread`, `agent:builtin:Explore`, `agent:builtin:general-purpose`, `agent:custom`, `generate_session_title`, `prompt_suggestion`, `quota_check`.
- **The events arrive beside the counters, and `claude_code.api_request` is the richer of the two.** One per request, with its own time, the four token counts, `cost_usd`, `model`, `query_source`, `skill.name`, `agent.name`, an `agent_id` on a subagent's requests, the `prompt.id` of the turn and the API's `request_id`.
- `claude_code.skill_activated` carries `skill.name`, `skill.source` (`userSettings` for the kit's skills, `bundled` for `code-review`, `builtin` for `security-review`) and `invocation_trigger` (`user-slash`, `nested-skill`, `claude-proactive`).
- **Auxiliary requests are a real share and are not in the transcripts.** Each Session makes a title request on Haiku and a quota check, and each turn makes a prompt-suggestion request that reads the whole cached context. In the full run's Session they were 9 of 31 requests and about a third of the cache-read tokens. The quota check (8 tokens in, 1 out) is an event but is not in the counters.
- The cost counter gives a dollar figure under the subscription sign-in, the same in the counters and the events: $0.53 for the full run's Session on Sonnet and $1.35 for the whole trial. It is a list-price estimate, not a charge.

**Names**

The full run was `/brig-work full` as the first prompt: the stand-in ran a Bash command, started an `Explore` subagent, called `/code-review low`, then `/security-review`, then the second kit skill (which started a `general-purpose` subagent), and wrote a summary.

| Requests | `skill.name` | `agent.name` | `query_source` on the counter |
| --- | --- | --- | --- |
| The outer skill's own, in its first turn (4) | `brig-work` | none | `main` |
| The `Explore` subagent the outer skill started (2) | `brig-work` | `Explore` | `subagent` |
| `/code-review low` (2) | `code-review` | none | `subagent` |
| `/security-review` on the main thread (2) | `security-review` | none | `main` |
| The subagent it started (2) | `security-review` | `general-purpose` | `subagent` |
| The second kit skill on the main thread (2) | `brig-review-interface` | none | `main` |
| The subagent it started (2) | `brig-review-interface` | `general-purpose` | `subagent` |
| The main thread once a background subagent had reported back, the skill's final summary included (4) | **none** | none | `main` |
| A plain prompt after the skill had finished (1) | none | none | `main` |

- **`skill.name` lasts for the turn that called the skill, not for the skill's whole run.** Subagents run in the background, and each one finishing starts a new turn (it shows as a `user_prompt` event). Requests in that turn carry no `skill.name` until the next skill is called. So the outer skill's label covered its first turn only, and its waiting, its calls to the next skill and its final summary were unlabelled.
- **An inner skill replaces the outer one's name.** Nothing on a request says a review ran under `brig-work`. The only trace is `invocation_trigger: nested-skill` on the `skill_activated` event, and only when the call came in the outer skill's own turn.
- A subagent inherits the name of the skill that started it, and adds its own `agent.name`.
- `/code-review` runs as a background copy of the session: its requests have `skill.name` and no `agent.name`, and the events call it `agent:custom`.
- **Names arrive as written on the counters and on `api_request`**, whether `OTEL_LOG_TOOL_DETAILS` is unset, `1` or `0`. The kit's skills land in `~/.claude/skills`, so Claude Code counts them as the user's own.
- `skill_activated` says `custom_skill`, and `user_prompt` says `command_name: custom`, unless `OTEL_LOG_TOOL_DETAILS=1`. With `1` the tool events also carry each tool's input, the whole prompt given to a subagent included. Usage accounting does not need it.

**Tying it to a Task**

- Every `sbx run` in the one Sandbox had a new `session.id` (seven Sessions, seven ids). **`/clear` replaces it** inside one process; `event.sequence` keeps counting across it.
- **The Bash tool has `CLAUDE_CODE_SESSION_ID`**, and it equals the exported `session.id` and the transcript's file name, before and after `/clear` and inside a subagent's Bash. So `brig-worker` can read the Session's id from its environment and report it with any call.
- **The Worker name and the time are enough for a request, but only through the events.** Each `api_request` event has its own time, the clocks agree, and a Worker runs one Session at a time, so a request falls between two moments the Coordinator holds (a claim, a Stage move). The counters cannot do this: a data point covers a 60-second window.
- Two cases where time alone is not enough. A closed pane leaves the old Claude running for up to 30 seconds beside a new Session ([Provisioning trial](22-provisioning-trial.md)); only `session.id` tells the two apart. And after `/clear` one Task has two ids, so an id reported once at the claim would miss the rest.

**For the record**

- `/usage` inside the Sandbox shows the account's plan limits, then a breakdown marked "sessions on this computer only". After the runs it listed `/brig-work` 19%, `/code-review` 7%, `/brig-review-interface` 6% and `/security-review` 3%. `/usage` on the host listed the host's skills and none of these.
- The transcripts inside (`~/.claude/projects/<project>/<session>.jsonl`, with subagents under `<session>/subagents/`) carry token counts per request, with `attributionSkill` and `attributionAgent` fields that match the export's labels. They would be a route with no export: read with `sbx exec`, no auxiliary requests.

**Bearing on other tickets**

- [Provisioning leftovers](26-provisioning-leftovers.md), on how the host side ends a Session: `pkill` through `sbx exec` sends the last counters, and `sbx stop` loses up to a minute of them.
- [Factory loop](07-factory-loop.md) and the question's own note that a split of review against implementation "depends on the `skill.name` check": the reviews are labelled, each with its own name, and so is the interface review skill. The rest of a run is partly `brig-work` and partly unlabelled, so "everything that is not a review" has to be taken as the remainder, and plan against implement needs the Stage moves and the events' times.
- [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md): the export needs one more port a Sandbox may reach, or one more thing accepted on the Worker's port. No token was sent with the export here; `OTEL_EXPORTER_OTLP_HEADERS` exists for one and was not tried.

**Changes from the plan**

- `sbx kit validate` ran before the Operator's approval and created `sbx-kit-builder`. Nothing else ran early.
- The settings-file check was planned only as a fallback. It was run anyway, with a control, because of the `dockerd` traces.
- The other path could not be forced with `NO_PROXY`, since the exporter ignores the proxy. The endpoint-only-the-proxy-could-carry attempt replaced it.
- The gRPC Session switched both signals, not the counters alone, which also showed `sbx run -e` replacing a kit's value.
- Eleven one-line prompts were sent, not fifteen.

**Cleanup and what is left**

`brig-usage-trial` and its rules are removed, `sbx-kit-builder` is removed (it needed `--force`, being still running), and the listener and the tmux server are stopped. `sbx ls` is empty, `sbx secret ls` shows the Operator's `anthropic` secret only, and `sbx policy ls` shows the two defaults only. No setting was changed. The host's own `claude` was opened once for `/usage` and closed with no prompt sent. Left: build output and the copied transcripts in the session scratchpad, and the images in sbx's cache.

**Not tested**

A subagent type of our own (documented to arrive as `custom`); a plugin or an MCP server; fast mode; `sbx stop` within 5 seconds of a request; other export intervals; a token on the export; what the exporter does while the listener is down, beyond the Session carrying on; which path the gRPC export took; a resumed Session; compaction; the default model.

## Comments

### 2026-12-28: trial plan (approved by the Operator as written, with Sessions on Sonnet)

Host state read before planning (nothing changed): sbx v0.57.0. One Sandbox exists, `brig-grpc-trial`, which belongs to [gRPC trial](28-grpc-trial.md) running in another session and is not touched. One global `anthropic` secret (the Operator's sign-in). Policy: the default plus that Sandbox's rules. Ports 47921 and 47922 are free. Claude Code is 2.1.358 on the host, as it was inside the Sandboxes of the earlier trials. On the host, Claude Code's Bash tool already has a `CLAUDE_CODE_SESSION_ID` variable, so the "can `brig-worker` learn the Session's id" check has a likely answer to confirm inside.

**Prepared so far**

- The listener is built and was rehearsed on loopback: an `http/protobuf` export, an `http/json` export and a gRPC export were each decoded and logged.
- The kit, the two skills and the scripts are written under `prototypes/usage-trial/`.
- **One step ran ahead of approval, by mistake.** `sbx kit validate` on the new kit built it, which created the `sbx-kit-builder` Sandbox. It holds no secret and no rule, it is part of the plan below, and cleanup removes it. If the plan is declined it is removed at once. By then `brig-grpc-trial` was gone from `sbx ls`, removed by its own session.

**What gets created**

- In this repo, under `prototypes/usage-trial/`: the listener, one kit, the scripts, and the received data.
- On the host: a small Rust listener on `127.0.0.1`, stopped by pid at the end. Port 47921 takes OTLP over HTTP (`http/protobuf` and `http/json`), port 47922 takes OTLP over gRPC. It decodes every export and writes it as one JSON line with the time it arrived, the `Host` header and the peer address. A private tmux server (`tmux -L brig-usage-trial`) holds the Sessions so the screen can be read and keys sent; herdr is not involved.
- In sbx:
  - `sbx-kit-builder`, made by the kit build and removed at the end (its volume stays, as it was found).
  - One Sandbox, `brig-usage-trial`: claude, no workspace, `--skills off`, `--memory 4g --cpus 2`, with one local kit and `-e OTEL_RESOURCE_ATTRIBUTES=brig.worker=usage-trial-worker`. A small git repository with a ten-line change is made inside it, for the reviews to read.
  - The kit, standing in for what the `brig-worker` kit would gain: the switches as Dockerfile `ENV` lines (`CLAUDE_CODE_ENABLE_TELEMETRY=1`, both exporters `otlp`, `http/protobuf`, endpoint `http://host.docker.internal:47921`), network rules for `localhost:47921` and `localhost:47922` scoped to the Sandbox, and two skills named as Brig's would be: `brig-work` and `brig-review-interface`.
  - No secret is stored, no setting is changed, no global rule is added.
- On the Operator's Claude subscription: one full run of the stand-in `/brig-work` (it starts `/code-review low`, `/security-review`, the second kit skill and two small subagents on the ten-line change), two short runs without the built-in reviews, and about fifteen one-line prompts. Sessions run on Sonnet to keep this small; which model runs does not change what is being checked.
- On the host's own Claude Code: one `claude` started in the tmux server from this repo, `/usage` typed, the screen read, then `/exit`. No prompt is sent.

**Checks**

- A. Does anything arrive. A Session started with `sbx run --name brig-usage-trial` and one one-line prompt, with nothing but the kit's `ENV` lines switching the export on. If nothing arrives: the same variables through `sbx create -e`, then through the `env` block of the Sandbox's user-level Claude settings, to find which route works.
- B. Path. Which path the export takes by itself (the `Host` header and peer address tell the proxy from the direct path), then the other path forced with `NO_PROXY` given to one Session. Then metrics alone switched to `grpc` on port 47922 for one Session.
- C. Timing. With the default intervals: when the events and the counters arrive after a request, measured at the listener. The Sandbox's clock against the host's.
- D. What arrives. Every attribute on `claude_code.token.usage` and `claude_code.cost.usage`, on the data point and on the resource, against the documented list. The same for `claude_code.api_request` and `claude_code.skill_activated`. Whether `brig.worker` is on every data point and every event.
- E. Names. The full run of `/brig-work`, then one plain prompt after it has finished: what `skill.name`, `agent.name` and `query_source` say for the outer skill's own requests, for each built-in review and its subagents, for the second kit skill and its subagent, and for a request made after the skill has ended. Then the short run twice more, with `OTEL_LOG_TOOL_DETAILS=1` and `=0`, for names as written against `custom`.
- F. Session id. `session.id` in two `sbx run`s and across `/clear`. `CLAUDE_CODE_SESSION_ID` as the Bash tool sees it, before and after `/clear` and inside a subagent, against the exported `session.id` and the transcript's file name.
- G. Ending a Session between two sends. One prompt, then ten seconds after the answer `sbx exec brig-usage-trial pkill -TERM -x claude`; the same again with `sbx stop`. What reached the listener each time, against the token counts in that Session's transcript. Once more with `pkill` in the middle of a long answer.
- H. Without a Session id. From the data of E: whether each request's event, by its Worker name and time, falls cleanly between the times a Coordinator would hold (start of Session, each skill step).
- I. For the record. `/usage` inside the Sandbox and on the host. The token counts in the transcripts inside, per request, against the export. What the cost counter says.

**Cleanup**

`sbx rm --force brig-usage-trial` (removes its rules), `sbx kit builder rm`, the listener and the tmux server stopped. Then compare `sbx ls`, `sbx secret ls` and `sbx policy ls` with the state above.

**Stop conditions**

Stop and report instead of working around it if: anything would need a daemon restart, a global setting, a global policy rule or a stored secret; anything would touch `brig-grpc-trial`; or Claude inside the Sandbox asks for anything beyond the stand-in prompts.
