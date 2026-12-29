# herdr and agents that do not run in a local pane

Research for ticket [02-herdr-remote-agents](../issues/02-herdr-remote-agents.md). Researched 2026-12-27 against herdr 0.9.5.

## Sources and how to read the citations

- **BIN**: the installed binary `/home/philip/.local/bin/herdr` (`herdr --version` prints `herdr 0.9.5`; `herdr status` reports client and server both 0.9.5, protocol 22, socket `/home/philip/.config/herdr/herdr.sock`). Citations name the exact command.
- **SCHEMA**: output of `herdr api schema --json` (protocol 22, `schema_version` 1).
- **DOCS**: the official docs at the release tag, `https://raw.githubusercontent.com/herdrdev/herdr/v0.9.5/docs/next/website/src/content/docs/<page>.mdx` (rendered at `https://herdr.dev/docs/<page>/`). Cited as `DOCS <page>:<line>`.
- **SRC**: the official repository `https://github.com/herdrdev/herdr` at tag `v0.9.5` (commit `2ecf19a9`). Cited as `SRC <path>:<line>`; browse at `https://github.com/herdrdev/herdr/blob/v0.9.5/<path>#L<line>`.
- **ISSUE #n**: `https://github.com/herdrdev/herdr/issues/<n>`.
- Project identity check: `herdr --help` prints `Home: https://herdr.dev`; `https://herdr.dev/llms.txt` says "Current stable release: 0.9.5" and links to `herdrdev/herdr` at `v0.9.5`; the CLI command set in the repo matches the binary.

Confidence tags: **[V]** verified in a primary source, **[I]** inferred from primary sources but not exercised, **[3P]** reported by a third party and not verified here, **[NF]** looked for and not found. Nothing in herdr was mutated for this research, so every "this would work" statement about writing to herdr is [I] unless it quotes documentation.

## Short answer

There is no way to put an agent in the herdr agents list without a pane: every agent row is a pane on some herdr server. The feature the user remembers is real and is called **saved SSH machines** ("Connecting machines"): the agents list merges agents from other herdr servers reached over SSH. That needs a herdr server running inside the Sandbox. The cheaper alternative is to give each Worker a host pane (running `sbx run` / `sbx exec`) and either let herdr read the screen (`HERDR_AGENT=claude`) or have a host-side process report state for that pane.

---

## 1. How the agents list is populated, and what the built-in integrations do

**An agent is a property of a pane.** [V]
- `agent.list` walks every workspace, tab and pane and keeps the panes whose terminal is an "agent terminal" (SRC `src/app/agents.rs:23-37`, `:370-380`). There is no separate agent registry.
- Live confirmation: `herdr agent list` on this machine returned two entries, each with `pane_id`, `tab_id`, `workspace_id`, `terminal_id` (BIN).
- DOCS `agents:6`: "Herdr tracks which panes contain agents".

**Two ways a pane becomes an agent.** [V] (DOCS `agents:12-66`)
1. *Supported by Herdr* (Claude Code is here): herdr finds the agent's **process** in the pane's foreground job, then reads the live bottom of the **pane screen** and applies a per-agent *detection manifest* to decide `idle` / `working` / `blocked` (DOCS `agents:64`). Process matching is by process name / argv (SRC `src/detect/mod.rs:198-228`, `:249-289`).
2. *Supported by the agent*: the agent (or any script) **reports** its own state with `herdr pane report-agent` / socket method `pane.report_agent` (DOCS `add-herdr-support:28-49`).

"When an integration also reports state, Herdr uses those reports instead of reading the screen." (DOCS `agents:64`)

**What the Claude Code integration installs and sends.** [V]
- `herdr integration status` here: `claude: current (v11) (/home/philip/.claude/hooks/herdr-agent-state.sh)`.
- `~/.claude/settings.json` has one hook: `SessionStart`, matcher `^(startup|resume|clear|compact|fork)$`, command `bash '.../herdr-agent-state.sh' session`.
- The script exits unless `HERDR_ENV=1`, `HERDR_SOCKET_PATH` and `HERDR_PANE_ID` are set, ignores subagents, then sends one newline-delimited JSON request to the unix socket: method `pane.report_agent_session`, params `pane_id`, `source: "herdr:claude"`, `agent: "claude"`, `seq`, `agent_session_id`, optional `agent_session_path`, `session_start_source` (file `/home/philip/.claude/hooks/herdr-agent-state.sh`).
- It reports **session identity only** (used to resume the conversation after a herdr restart). It does not report state. DOCS `integrations:112`: "Claude Code state comes from Herdr's screen manifest detection."
- Live confirmation that Claude state is screen-derived: `herdr agent explain w4:p7` printed `rule: osc_title_working (region=osc_title ...)`, manifest `remote:.../agent-detection/remote/claude.toml 2026.10.11.1`, i.e. state came from the terminal title glyph and screen rules (BIN).
- Only Pi, OMP, Kimi, OpenCode, Kilo and MastraCode integrations report state themselves (DOCS `integrations:62`).

**Environment herdr injects into every pane process** [V]: `HERDR_ENV=1`, `HERDR_PANE_ID`, `HERDR_TAB_ID`, `HERDR_WORKSPACE_ID`, `HERDR_SOCKET_PATH`, `HERDR_BIN_PATH` (DOCS `add-herdr-support:19-26`; observed in this session with `env | grep -i herdr`).

**herdr already documents the sandbox case.** [V] DOCS `agents:68-72`, "VMs and sandbox wrappers":
> On Linux and macOS, a host-visible wrapper can hide the real agent process from Herdr. Set `HERDR_AGENT=<agent>` on the wrapper command to tell Herdr which existing agent screen manifest to use. ... The hint applies only to that foreground process. Herdr cannot see it if you set it only inside a VM or container.

Implementation: on Linux the hint is read from `/proc/<pid>/environ` of the pane's foreground process group leader, then other members of the foreground job, and it wins over process-name detection (SRC `src/platform/linux.rs:786-796`, `src/platform/mod.rs:603-611`, `src/pane.rs:805-924`).

## 2. States an agent can report, and extra detail (Task, stage)

**States.** [V]
- Reportable (`PaneAgentState`): `idle`, `working`, `blocked`, `unknown` (SCHEMA `request.$defs.PaneAgentState`; BIN `herdr pane` help: `--state idle|working|blocked|unknown`).
- Effective (`AgentStatus`): `idle`, `working`, `blocked`, `done`, `unknown` (SCHEMA). `done` is not reportable: "`done` means idle and not yet seen" (DOCS `socket-api:421-422`).
- Meanings: `blocked` = needs the user to decide something; `unknown` = agent present but unclassified (BIN `herdr --skill`).
- State rolls up to tab and workspace and drives waits, notifications and sounds (DOCS `agents:119-125`, `socket-api:674-675`).

**Extra detail is supported, as display-only pane metadata.** [V] Method `pane.report_metadata`, CLI `herdr pane report-metadata <pane_id> --source ID ...` (SCHEMA `PaneReportMetadataParams`; DOCS `socket-api:727-771`, `cli-reference:309-330`):

| Field | What it does | Limits |
| --- | --- | --- |
| `display_agent` | Replaces the visible agent name | 80 chars |
| `title` | Pane title | 80 chars |
| `state_labels` | Text shown instead of the state word, keyed by `idle`/`working`/`blocked`/`done`/`unknown` | 80 chars each |
| `tokens` | Arbitrary named values, e.g. `task=...`, `stage=...` | name `^[A-Za-z0-9_-]{1,32}$`, value 80 chars, 16 keys per report, 32 retained per pane |
| `ttl_ms` | Optional expiry | 1 to 86,400,000 |
| `seq` | Ordering guard per `source` | monotonically increasing |

- Tokens come back in `agent list` / `pane get` (`tokens` map in SCHEMA `AgentInfo`) and can be used to filter and sort the agents view through `agent.view.set` (DOCS `socket-api:370-423`).
- **Showing tokens in the sidebar needs a config change**: add `$name` to `[ui.sidebar.agents] rows` (BIN `herdr --default-config`: "Custom values reported through pane metadata use a $name token"; DOCS `configuration:458-476`). Default rows are `[["state_icon","machine","workspace","tab"],["agent"]]`.
- Without any config change, `display_agent` is what the default `agent` row shows (order: `display_agent`, agent name, agent label, title; SRC `src/client/shell/agent_sidebar.rs:275-280`), and `state_labels` replaces the state text where `state_text` is shown (same file `:287-290`).
- Token metadata is not restored after a herdr server restart (DOCS `socket-api:769`).
- `pane.report_agent` has a `message` field ("Add `--message` to explain a block", DOCS `add-herdr-support:46`). It is stored (SRC `src/terminal/state.rs:18-22`) but I found no code that displays it, and ISSUE #4732 states it does not appear in `agent get`, `agent list` or `pane get`. [I] Treat `message` as write-only in 0.9.5 and use tokens for visible text.

## 3. Can an outside process register or update an agent?

**It can update any existing pane. It cannot create an agent without a pane.** [V]

- What identifies the agent: the **pane id** (e.g. `w4:p7`), required in every report method (SCHEMA: `pane_id` is `required` in `PaneReportAgentParams`, `PaneReportAgentSessionParams`, `PaneReportMetadataParams`, `PaneReleaseAgentParams`). An unknown pane id returns `pane_not_found` (SRC `src/app/api/panes.rs:1559-1561`). There is no arbitrary agent id. A live agent may also have a unique *name* (`[a-z][a-z0-9_-]{0,31}`) set with `herdr agent rename`, but the name attaches to a pane's occupant (BIN `herdr --skill`).
- The caller does not have to be inside the pane. The methods take an explicit `pane_id`, and the docs' own example reports for `w1:p1` from elsewhere (DOCS `agents:142-151`). Any process running as the same user that can open the socket can call them: the socket is a unix domain socket, mode `0600`, with no other authentication (SRC `src/api/server.rs:29`, `src/server/socket_paths.rs:12`; `ls -la ~/.config/herdr/` shows `srw-------`).

**Exact commands / methods.** [V] (BIN `herdr pane` help; SCHEMA; DOCS `cli-reference:271-299`)

```
herdr pane report-agent <pane_id> --source ID --agent LABEL --state idle|working|blocked|unknown
      [--message TEXT] [--seq N] [--agent-session-id ID] [--agent-session-path PATH] [-- RESUME_COMMAND...]
herdr pane report-agent-session <pane_id> --source ID --agent LABEL [--seq N] ...
herdr pane release-agent <pane_id> --source ID --agent LABEL [--seq N]
herdr pane report-metadata <pane_id> --source ID [--display-agent TEXT] [--title TEXT]
      [--state-label STATUS=TEXT] [--token NAME=VALUE] [--clear-token NAME] [--seq N] [--ttl-ms N]
```
Socket equivalents: `pane.report_agent`, `pane.report_agent_session`, `pane.release_agent`, `pane.report_metadata`, `pane.clear_agent_authority`. Transport: one JSON object per line, `{"id":"...","method":"...","params":{...}}` (DOCS `socket-api:608-623`).

**Rules that matter for a reporter.** [V unless marked]
- `--source` must be stable and must not start with `herdr:` (DOCS `add-herdr-support:48`). A state report from `herdr:claude` / `claude` is downgraded to a session-only report and its state is ignored (SRC `src/app/actions.rs:1500-1505`, `src/agent_resume.rs:163-176`).
- `--seq` should increase forever per source; lower or equal values are silently ignored (DOCS `add-herdr-support:49`).
- A reported state overrides screen detection for that pane, except that a blocker visible on screen for the same known agent still forces `blocked` (SRC `src/terminal/state.rs:2404-2420`, `:2078-2089`).
- A report naming a *known* agent that differs from the agent herdr detected in the pane is dropped (SRC `src/terminal/state.rs:733-735`, `:1698-1704`).
- For a label herdr does not know (a "self-reported agent"), herdr cannot see the process, so it clears the agent when the pane is back at its idle shell prompt, checked about once a second (SRC `src/pane.rs:384-412`, `src/terminal/state.rs:1879-1919`; DOCS `add-herdr-support:89`). Consequence [I]: a pane used only as a status row must keep a foreground process alive (the `sbx` client, a log tail, the relay itself); a report made against a pane sitting at its prompt will be cleared within seconds.
- Custom labels can be watched but not driven through the agent surface: `agent prompt`, `agent send-keys` and `agent start` reject them with `agent_not_ready`; `pane send-text` / `pane send-keys` / `pane run` still work [3P] (ISSUE #4732, open, several independent reports on 0.9.5). This does not matter if Workers pull Tasks over HTTP.
- Reported pitfalls on 0.9.5 Linux [3P] (ISSUE #4732, comment of 2026-12-14): a report sent before the wrapper process takes the foreground is dropped with exit 0, and a pane can then "latch" and refuse that label until the pane is recreated. Workaround used there: report a few seconds after the wrapper starts, and call `release-agent` when it exits.

**`herdr agent ...` and `herdr api ...` do not help here.** [V] `herdr agent` subcommands (`list`, `get`, `read`, `send-keys`, `prompt`, `rename`, `focus`, `wait`, `attach`, `start`, `explain`) all act on agents that already occupy panes; `agent start` requires `--pane ID` and a built-in `--kind` (BIN `herdr agent`). `herdr api` has only `snapshot` and `schema` (BIN `herdr api`). There is no generic "call method" CLI; a raw client must speak to the socket.

## 4. `--machine`, `--remote`, and whether either fits a Sandbox

**What they are.** [V]
- `herdr --remote <ssh-target> [--session <name>]`: attach the local herdr UI to **one herdr server running on another host**, over SSH. "The remote server keeps the panes running and sends their terminal content and session state over SSH" (DOCS `how-to-work:71-82`). Implementation: local herdr spawns `ssh -T <target> <remote herdr> --session <s> remote-client-bridge` (SRC `src/remote/attach.rs:397-419`, `:3041-3058`).
- `herdr machine add <ssh-target>`: save an SSH host as a *machine*. The local UI then shows Local plus every saved machine in one window, and "The agent list includes connected machines" (DOCS `connecting-machines:6`). Unselected machines "keep updating their workspace information, agent states, and notifications without streaming their pane screens" (`:58`). Default agent rows show a `machine` token when several machines are present (`:114`). Added in 0.9.0 (SRC `CHANGELOG.md:188`).
- `herdr --machine <label-or-id> <command>`: run API-backed CLI commands (`workspace`, `tab`, `pane`, `notification`, `agent`, `api snapshot`, ...) against a saved machine's server, via `ssh ... remote-api-bridge` (DOCS `cli-reference:70-85`; SRC `src/remote/attach.rs:2711-2728`). Added in 0.9.1 (SRC `CHANGELOG.md:129`).

**So "remote agents" is a documented feature, but it means "agents in panes of another herdr server".** [V] "Each machine keeps its own Herdr server, sessions, and running processes" (DOCS `connecting-machines:8`).

**Requirements.** [V]
- Normal OpenSSH access from the host to the target (`ssh workbox` must work); authentication stays with OpenSSH (DOCS `connecting-machines:18-28`, `:120`).
- A herdr binary and a running herdr server on the target. `machine add` checks, offers to install/update after confirmation in an interactive terminal, and starts the server. It copies the local binary when platforms match, otherwise downloads from `https://herdr.dev/latest.json`; installs to `~/.local/bin/herdr` (DOCS `persistence-remote:76`, `:97`; `connecting-machines:52`).
- Targets: Linux or macOS on x86_64 / aarch64 (DOCS `connecting-machines:28`).
- A machine profile targets **one remote session**, so one Sandbox is one machine entry (DOCS `connecting-machines:40`).
- Background connections never answer prompts or install anything (DOCS `connecting-machines:96`).

**Does it fit a Sandbox?** Plausibly yes, at a real cost. [I, partly 3P]
- `sbx` (v0.57.0 is installed here at `/home/philip/.docker/sbx/bin/sbx`) has an experimental `sbx setup ssh` that writes SSH config so `ssh <name>.sbx` "connects with no prompts"; no client key, authentication is the sbx daemon's local socket (`sbx setup ssh --help`). [V that the command exists; not run]
- A third-party plugin, `https://github.com/dvdksn/sbx-herdr` ("Herdr integration for Docker Sandboxes", requires herdr 0.9.3+), does exactly this: its manager "calls Herdr's native machine setup for `<sandbox>.sbx`, using the `default` session. Herdr handles installation and approval prompts." (its `README.md`). [3P, not run]
- Cost and consequences [I]: the Worker must be started **as a pane of the herdr server inside the Sandbox** (e.g. `herdr --machine <label> pane run ...`), not by `sbx run`/`sbx exec` directly; herdr must be installed in each Sandbox (image or first-connect install, which needs an interactive approval and possibly network egress to herdr.dev); each Sandbox adds a machine row and a persistent SSH bridge; Claude state would come from herdr's normal screen detection inside the Sandbox, with no host-side relay. The trust direction is acceptable: the host connects out to the Sandbox, and the Sandbox is never given the host socket. The host UI does render untrusted terminal output, as any pane would.
- Known rough edges with saved machines: ISSUE #5634 (open: SSH probes trip OpenSSH 10 `PerSourcePenalties`), ISSUE #4291 (open: bridge restarts a server that was explicitly stopped). [3P titles only]

**Could a process inside the Sandbox reach the host's herdr directly?** No sensible way. 
- The API is a unix domain socket only: `~/.config/herdr/herdr.sock` (named sessions: `~/.config/herdr/sessions/<name>/herdr.sock`), overridable with `HERDR_SOCKET_PATH` (DOCS `socket-api:608-650`). [V]
- No TCP listener exists: no `TcpListener`/`TcpStream` anywhere in `src/` or `crates/`, and the docs mention none. [V by grep / NF]
- Exposing the socket to a Worker (bind mount, `socat`, reverse SSH) would hand an untrusted agent full control of the host: the same socket offers `pane.send_text`, `pane.send_keys`, `pane.split`, `plugin.link`, `server.stop` with no per-method permissions (SCHEMA method list). [V for the method list; the conclusion is a judgement] ISSUE #4732's last comment makes the same point: "that socket can drive every pane, which is what a sandbox is there to prevent."
- Whether a unix socket can be shared into an sbx microVM at all was not tested. [NF]
- Running `herdr --remote <host>` or `--machine` from inside the Sandbox would require giving the Sandbox SSH access to the host: rejected for the same reason. [I]

## 5. The realistic route: the Worker runs in a host pane

If the Coordinator (or the user) starts each Worker in a host herdr pane with `sbx run ...` or `sbx exec -it ...`:

**What herdr detects with no help.** [V mechanism, 3P result] The pane's foreground process is `sbx`, which is not a known agent name (SRC `src/detect/mod.rs:198-228`), so the pane is a plain terminal: no agent row, no state. ISSUE #6498 (2026-12-18) reports exactly this for sbx v0.57.0 on Windows ("herdr shows no agent and no status for that pane. The foreground process is `sbx.exe`").

**Option A: screen detection through the wrapper.** Launch as `HERDR_AGENT=claude sbx run ...`. herdr then treats the pane as Claude Code and classifies `idle`/`working`/`blocked` from what Claude draws in the pane (title glyph, prompt box, permission dialogs). [V that this is the documented Linux/macOS mechanism: DOCS `agents:70`; SRC `src/pane.rs:868-924`. Not exercised with sbx here.]
- Requires the Worker's Claude Code to run **interactively with its TUI attached to that pane**. A headless Worker (`claude -p`, SDK, no TUI) draws nothing the manifest recognises; a known agent with no matching rule falls back to `idle` (DOCS `agents:76`). [I]
- Also depends on `sbx` passing Claude's OSC title and screen through unchanged. ISSUE #6498 notes the same sbx session shows Claude's status in a Windows Terminal tab title, which suggests the title does pass through. [3P]
- ISSUE #5311 claimed (macOS, 0.9.5) that the hint only worked when the foreground was a recognised runtime such as python; it was closed as not reproducible, and the Linux code path reads the hint for any foreground leader. [3P vs V-in-source; needs a one-minute prototype]
- The Claude integration hook inside the Sandbox does nothing (no `HERDR_*` env, no socket), so session resume after a herdr restart is not available. [I]
- No relay needed; Task/stage text would still need a host-side `report-metadata` call.

**Option B: a host-side reporter speaks for the Worker.** The Coordinator already knows each Worker's state from its HTTP calls (claimed a Task, heartbeat, blocked on a question, finished). A host process maps that to herdr:

```
herdr pane report-agent  <pane> --source orchestrator --agent worker --state working --seq <ns>
herdr pane report-metadata <pane> --source orchestrator-display --display-agent "worker-3" \
      --token task="T-42 add retry" --token stage=review --seq <ns>
herdr pane release-agent <pane> --source orchestrator --agent worker --seq <ns>   # on exit
```
- All three calls and their parameters are documented (section 3). [V] Their combined behaviour for a pane that runs `sbx` was not exercised. [I]
- The pane id is known to whoever creates the pane: `herdr pane split ... --no-focus` returns `.result.pane.pane_id`, and the process started in the pane sees `HERDR_PANE_ID` on the host side (BIN `herdr --skill`). The Coordinator needs a Worker-to-pane mapping; the launcher can register it.
- Works for headless Workers too: the pane only has to keep a foreground process (the `sbx` client or a log tail).
- Use a label that is not a built-in agent name (`worker`, `sbx-claude`), or herdr's own detection and the report can fight (section 3). Using a custom label costs `agent prompt`/`agent start` support, which this design does not need.
- Trust: the untrusted Worker never touches the herdr socket. It can only influence the row through the fields the Coordinator chooses to forward; herdr strips control characters and caps display text at 80 chars (DOCS `socket-api:765`). The reporter is deterministic host code, in line with keeping orchestration in the service.

**Option C: prior art that polls the screen.** The `dvdksn/sbx-herdr` plugin runs on the host as a herdr plugin (`[[startup]]`, `pane.created`, `pane.focused` hooks), finds panes whose foreground process is an `sbx run|exec` attachment, reads the pane with `pane.read` (`source: "detection"`), classifies it with `herdr agent explain --file <screen> --agent <agent> --json`, and reports `pane.report_agent` with agent label `sbx-<agent>` and source `dvdksn.sbx-herdr` (its `internal/herdr/client.go`, `herdr-plugin.toml`, `README.md`). [3P, read but not run] It shows that Option B's reporting calls are used in practice for sbx panes; ISSUE #4732 (comment of 2026-10-01) confirms panes reported that way "show up with the right state and `agent wait` works".

## 6. Notifications

**Automatic, from agent state.** [V] (SRC `src/app/actions.rs:77-93`, `src/server/notifications.rs:21-62`; DOCS `configuration:482-520`)
- A toast is raised when an agent in a background tab becomes `blocked` ("needs attention") or goes from working to idle ("finished"). Text format: `<agent label> needs attention: <workspace> · <n>[ · <tab>]` / `<agent label> finished: ...`.
- Nothing is shown for the active tab.
- Delivery is `[ui.toast] delivery`: `off` (the shipped default), `herdr` (in-app toast, position configurable), `terminal` (asks the outer terminal to show a desktop notification; also works over SSH), `system` (OS notification service). **This machine's config sets `delivery = "terminal"`** (`~/.config/herdr/config.toml`).
- Sounds: `[ui.sound]` plays a "done" or "request" sound on the same transitions, with per-agent overrides keyed by agent label (DOCS `configuration:501-520`).
- These key off semantic state, so a pane whose state is *reported* (Option B) gets them too: "`state` controls waits, notifications, and rollups" (DOCS `agents:153`).
- A blocked agent also marks its pane, tab and workspace as blocked in the sidebar; a `done` agent stays highlighted until viewed (DOCS `agents:119-125`). Saved machines contribute notifications as well (DOCS `connecting-machines:58`).

**Explicit.** [V] (BIN `herdr notification`; SCHEMA `NotificationShowParams`; DOCS `cli-reference:134-140`; SRC `src/app/api.rs:19`, `:1271-1319`, `src/server/headless/notifications.rs:222-260`)
```
herdr notification show <title> [--body TEXT] [--position top-left|top-right|bottom-left|bottom-right] [--sound none|done|request]
```
Socket method `notification.show` with `title` (required), `body`, `position`, `sound`.
- Uses the configured `[ui.toast]` delivery; `--position` only affects in-app toasts; `--sound` defaults to `none`.
- Title is capped at 80 chars and body at 240; newlines become spaces.
- Rate-limited to one API notification per second. The response says `shown: true|false` with a `reason`: `shown`, `disabled` (delivery off), `rate_limited`, `no_foreground_client` (no UI attached), `busy` (an in-app toast is already up).
- It is not tied to a pane, so it carries no "jump to pane" target (the toast is created with `target: None`).
- Can be sent to a saved machine with `herdr --machine <label> notification show ...` (DOCS `cli-reference:81`).

## 7. Stability

- The socket API is documented (DOCS `socket-api`, 958 lines) and machine-readable: `herdr api schema --json` emits JSON Schema for requests, responses, errors and events with `protocol: 22`, `schema_version: 1` (BIN). [V]
- Compatibility statement: "JSON API clients should ignore unknown fields and handle unsupported methods as normal errors"; client and server builds need not match once both support "stable endpoint generation 1" (DOCS `socket-api:942-958`). There is no stated semver or deprecation policy for individual methods. [V / NF]
- Recommended layer: "Most automation should start with the CLI wrappers" (DOCS `socket-api:8`); `HERDR_BIN_PATH` plus the CLI is "the portable choice" for reporters (DOCS `add-herdr-support:99`). [V]
- herdr is pre-1.0 and moves fast: 0.9.0 on 2026-09-07 to 0.9.5 on 2026-10-14, each with behaviour changes (SRC `CHANGELOG.md`). The Claude hook is at integration version 11. Detection manifests update from herdr.dev in the background without a release (DOCS `agents:86`), so screen detection (Option A) can change underneath us; reported state (Option B) does not depend on manifests. [V]
- Roadmap: no roadmap document found in the repo or docs. [NF] Relevant tracker items:
  - ISSUE #6498 (closed "not planned", 2026-12-18): sbx panes show no agent on Windows; maintainer bot reply confirms `HERDR_AGENT` "currently supports Linux and macOS only".
  - ISSUE #4732 (open): asks to scope reported labels to a process, expose `--source` in reads, and let `agent prompt` address reported agents; includes the sbx and sandbox-wrapper cases and a proposal for `pane report-agent --pid N`.
  - ISSUE #5311 (closed stale): `HERDR_AGENT` hint scope.
  - ISSUE #6278 (open): on Windows each pane with an externally reported agent costs about 0.1 CPU core. Windows only by its title; not checked on Linux.
  - No issue or doc proposes pane-less ("virtual") agents or a network API. [NF]

---

## Feasible routes for showing a sandboxed Worker in herdr

Ranked for v1 (single user, Linux host, untrusted Workers, deterministic orchestration).

1. **Host pane per Worker + Coordinator-side reporter (Option B).** One host pane runs the Worker's `sbx` attachment (or a log tail for a headless Worker); a small deterministic host component calls `pane report-agent`, `pane report-metadata`, `pane release-agent` using state the Coordinator already has.
   - Gives: agent row, `working`/`blocked`/`idle`/`done`, automatic notifications and sounds, Task and stage text (`display_agent` with no config change; `$task`/`$stage` tokens with a two-line sidebar config change), `herdr agent wait` for scripts.
   - Costs: a launcher that creates the pane and records Worker-to-pane id; a reporter (CLI calls are enough) with increasing `seq`; delay the first report until `sbx` holds the foreground and release on exit; custom label means no `agent prompt`. Needs a short prototype to confirm behaviour against an `sbx` foreground.
   - Works whether Workers are interactive or headless, and keeps the herdr socket away from the Sandbox.

2. **Host pane per Worker + `HERDR_AGENT=claude` (Option A).** Launch `HERDR_AGENT=claude sbx run ...` in the pane and let herdr read Claude's screen.
   - Gives: genuine Claude state including permission prompts, for almost no code.
   - Costs: only works for interactive Claude Code TUIs attached to the pane; state is herdr's reading of the screen, not the Coordinator's view of the Task; depends on manifests and on sbx passing the screen through; Task/stage text still needs `report-metadata` from the host. Can be combined with route 1 by reporting metadata only.

3. **Sandbox as a saved SSH machine (the documented "remote agents" feature).** `sbx setup ssh`, then `herdr machine add <sandbox>.sbx`, and start the Worker as a pane of the herdr server inside the Sandbox.
   - Gives: first-class rows under a machine heading, full herdr control and screen detection inside the Sandbox, no relay.
   - Costs: herdr installed and a server running in every Sandbox; interactive approval on first add unless pre-installed in the image; Worker launch goes through herdr instead of `sbx exec`; one machine entry and SSH bridge per Sandbox; relies on an experimental sbx command and on herdr features three months old with open reliability issues. Too heavy for v1; worth revisiting if Sandboxes become long-lived.

4. **Install the third-party `dvdksn/sbx-herdr` plugin.** Labels `sbx run`/`sbx exec` panes as `sbx-claude` and classifies state by polling the screen.
   - Costs: third-party Go code running on the host with socket access; needs Go 1.23+ to build; state is screen-derived like route 2, with a few seconds' lag; no Task/stage. Useful as a reference implementation more than a dependency.

5. **No agent rows; notifications only.** The Coordinator calls `herdr notification show "Worker 3 blocked" --body "T-42 needs an answer" --sound request` on the events that matter.
   - Costs: almost nothing, but no persistent state in the agents list, one notification per second, dropped when no client is attached, no jump-to-pane. A sensible fallback or complement to route 1.

Not feasible: an agent row with no pane (not in the API), and any route that gives the Sandbox the host herdr socket (full host control for an untrusted agent).

## Open questions research could not settle

- Does `HERDR_AGENT=claude sbx run ...` actually produce a correctly classified Claude row on this Linux host with sbx v0.57.0? The mechanism is documented and present in source; ISSUE #5311 casts some doubt. Needs a prototype in a scratch named session (`herdr --session <test>`).
- For route 1: exact behaviour of a custom-label report on a pane whose foreground is `sbx` (timing of the first report, the "latch" described in ISSUE #4732, what happens across `sbx` reconnects). Needs the same prototype.
- If a reporter uses the label `claude` with its own source on a pane where herdr detects nothing, the "back at the shell prompt" cleanup does not apply (it only covers unknown labels, SRC `src/terminal/state.rs:1879-1883`); how such a row is cleared without `release-agent` was not traced.
- Whether the `message` field of `pane.report_agent` is shown anywhere in the UI (no reader found in source).
- Whether `herdr machine add <name>.sbx` works non-interactively, what it installs in the Sandbox, and what network egress it needs. The third-party plugin's README says it works; not run.
- Whether sbx can share a host unix socket into a Sandbox at all (only relevant to the rejected route).
- Cost of many reported panes on Linux (ISSUE #6278 measures Windows only).
- Whether Workers in v1 are interactive TUIs or headless: this decides between routes 1 and 2 and is a design decision, not a research question.
