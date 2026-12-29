# herdr integration

Type: grilling
Status: resolved
Blocked by: 02, 07

## Question

Should Workers appear in the herdr agents list in v1, and if so how?

Decide given what the research found: what a Worker reports, by what route, and whether this belongs in v1 or is deferred.

Options the research surfaced:

- One host pane per Worker, with a host-side reporter that tells herdr the Worker's state and its Task and stage.
- One host pane per Worker, started with herdr's documented wrapper hint so herdr reads Claude's screen through the pane (interactive Workers only; unverified on this machine).
- Each Sandbox registered as a herdr SSH machine, with herdr running inside it.
- Reusing or learning from the existing third-party sbx plugin for herdr rather than building our own.

Whether Workers run as interactive sessions the Operator can see, or headless, decides between the first two.

Facts from [Factory loop](07-factory-loop.md) that bear on this:

- Workers are interactive Claude Code sessions, one host pane each, started by the Operator. Headless is not a v1 mode, so both host-pane options above are open.
- The Coordinator knows each Worker's Task, Stage, Change and round, and whether it is waiting for the Operator, which is what a host-side reporter would have to show.

Facts from [Worker provisioning](10-worker-provisioning.md) that bear on this:

- `brig worker open <name>` is the one supported way a Worker's pane starts: it runs the interactive session in the current pane. Anything herdr needs at that moment (a wrapper hint, a reporter) can hang off that command.
- A Worker is named `<repository>-<n>` or `research-<n>` unless the Operator names it, and its Sandbox is `brig-<worker>`.

## Answer

Settled with the Operator over three rounds. `GLOSSARY.md`: no change. No ADR: nothing here is hard to reverse. Rests on [herdr trial](24-herdr-trial.md), which checks the mechanism below; a failed check reopens this ticket.

### The split

- **herdr and the Coordinator show different things.** herdr is where the Operator inspects what a Worker's session is doing. The Coordinator and the board show where the Task is in the factory. Neither feeds the other.
- **The Coordinator never knows herdr exists.** It stores no pane, makes no herdr call, and gains nothing in its interface from this ticket.

### What v1 does

- **In v1, and optional.** Workers show in herdr's agents list when `brig worker open` runs inside a herdr pane (`HERDR_PANE_ID` is set). Outside herdr nothing happens. A herdr failure is logged and ignored, and never stops the session from opening.
- **The state comes from Claude's screen.** `brig worker open` starts `sbx` with `HERDR_AGENT=claude`, herdr's documented hint for a wrapper that hides the agent. herdr then reads Claude's screen through the pane and shows working, idle or blocked as it does for any Claude Code pane.
- **The row is named after the Worker.** One host-side call from `brig worker open`, made when the session starts, replaces the visible name "claude" with the Worker's name (`api-2`, `research-1`). Which herdr call does this (`pane report-metadata --display-agent` or `agent rename`) is for the trial to pick.
- **Brig never reports a state.** A reported state overrides herdr's reading of the screen. The Operator uses herdr's own "Claude is waiting" detection, such as when a session asks a question, and it must keep working exactly as it does for any other pane.
- **Brig changes nothing in the Operator's herdr config.** Toasts and sounds follow whatever is set there. On this machine toasts go to the terminal.

### What herdr does not show

- **No Task and no Stage in the row.** To see which Task a Worker holds, the Operator looks at the board or `brig worker list`. Adding them later would need a host-side process that watches the Coordinator for as long as the pane lives, and a sidebar change in herdr's config; nothing decided here stands in its way.
- **No signal for a Task that waits on the Operator.** A Worker waiting on a "review first" decision sits in a blocking call, so its row says "working", possibly for hours. That is accurate about the session and says nothing about the Task. The Operator expects Workers to ask questions in the pane rarely, since they run a fixed loop.
- **Known limit.** herdr's Claude Code hook does nothing inside a Sandbox (no herdr environment, no socket), so herdr cannot resume a Worker's conversation after a herdr restart.

### The Lead

- **The Lead leaves Worker panes alone in herdr.** It neither reads them (`herdr agent read`, `herdr pane read`) nor types into them (`herdr agent prompt`, `herdr pane send-text`). Reading one would bring Worker-written text into the Lead's context without the marked blocks `brig` puts around it; typing into one would steer a Worker outside the Coordinator. The Lead reaches Workers only through `brig`.
- **Nothing enforces this.** The host side is trusted, so it is an instruction in the Lead's skills.

### Facts looked up

- herdr 0.9.5 is installed and the Operator works inside it; `~/.config/herdr/config.toml` sets `[ui.toast] delivery = "terminal"`. The third-party `dvdksn/sbx-herdr` plugin is not installed (the only plugin is a local workspace-history one).
- herdr reads the hint from the environment of the pane's foreground process group leader and then of the other processes in the foreground job, so the variable has to be on a host process in the pane, not inside the Sandbox. See section 1 of [the herdr findings](../research/herdr-remote-agents.md).
- A state reported for a pane overrides screen detection for it, except for a blocker visible on screen. See section 3 of the findings.
- `herdr notification show` raises a toast that is not tied to any pane, limited to one a second and dropped when no client is attached. See section 6 of the findings.
- Nothing was run in herdr during this ticket. Every mechanism above is from the documentation and source read in [herdr remote agents](02-herdr-remote-agents.md).

### Considered and dropped

- A host-side reporter that sets the row's state from the Coordinator's view of the Task: it mixes the two views the Operator wants kept apart, and it cannot see a session that has stalled or is asking a question.
- Each Sandbox as a herdr SSH machine, with herdr running inside it: the Operator is not against it, but it is not needed to inspect a Worker through its pane. It would add herdr's session resume, at the cost of herdr installed and running in every Sandbox. It is one of the two routes left if the trial fails.
- The third-party sbx plugin for herdr: third-party code on the host's herdr socket, for the same screen-read state the hint gives.
- Deferring herdr past v1: the Operator wants sandboxed agents in the agents list in v1.

### If the trial fails

This ticket reopens. The routes that keep the split are Brig reading the pane's screen itself and reporting what it sees (what the third-party plugin does), or the SSH machine route. A reporter driven by the Coordinator's state stays dropped.

### Passed to other tickets

- **[herdr trial](24-herdr-trial.md)** (new): run the hint and the naming call through `sbx` in a scratch herdr session.
- **[Worker provisioning](10-worker-provisioning.md)** (resolved, comment added): `brig worker open` sets the hint and names the row when it is inside a herdr pane.
- **Telling the Operator** (map, not yet specified): herdr's agents list carries no signal for a waiting Task. A pane-less herdr toast, fired by the host side when a Task starts waiting, is a candidate there and nothing more.
- **The host CLI and the Lead's skills** (map, not yet specified): the instruction that the Lead leaves Worker panes alone in herdr; what `brig worker open` does inside a herdr pane.

## Comments

- **From [Sandbox reuse](16-sandbox-reuse.md)**, resolved in a parallel session. `brig worker open <name> --loop` keeps a host-side `brig` process in the pane for the pane's whole life and starts a new Session, a new `sbx run`, for each Task ([ADR](../../../docs/adr/0009-one-session-per-task-looped-from-the-host-side.md)). Nothing decided here changes, but two things follow. In loop mode `brig` cannot replace itself with `sbx`, so the hint has to work from a child's environment. And between Sessions the pane shows `brig` waiting, with no Claude screen for herdr to read. [herdr trial](24-herdr-trial.md) now checks both.
- **From [herdr trial](24-herdr-trial.md)**, run on 2026-12-28. Every check passed, so nothing here reopens. The naming call is `herdr pane report-metadata --display-agent <worker>`, made before `sbx` starts. It stays on the pane after the session ends, so `brig worker open` clears it on exit, and it is lost on a herdr server restart. The hint works when `sbx` is a child of a `brig` process that holds the pane. Three things the decision did not foresee: herdr's toasts always say "claude", never the Worker's name; between two Sessions in loop mode the row disappears after about 30 seconds, unless `herdr agent rename` was also called, which keeps a row with state "unknown"; and a Session ended mid-turn shows as "done", which raises a "finished" toast when its tab is in the background.

- **From [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md).** The one choice [herdr trial](24-herdr-trial.md) left open is settled: an idle Worker has no row. Brig makes no `herdr agent rename` call, so in loop mode the row goes about 30 seconds after a Session ends and returns with the next one.
