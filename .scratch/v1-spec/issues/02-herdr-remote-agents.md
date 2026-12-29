# herdr remote agents

Type: research
Status: resolved

## Question

How can an agent that is not running in a local herdr pane (a Worker inside an sbx Sandbox) show up in the herdr agents list (herdr 0.9.5, installed on this machine)?

- How the agents list is populated today, and what the built-in integrations do.
- What states an agent can report, and whether extra detail (current Task, stage) can be attached.
- Whether an outside process can register or update an agent through the socket API or the `herdr agent` / `herdr api` commands.
- What `--machine` and `--remote` (SSH) offer, and whether either fits a Sandbox.
- What notifications herdr can raise and how they are triggered.

## Answer

Full findings: [../research/herdr-remote-agents.md](../research/herdr-remote-agents.md) (herdr 0.9.5; binary, `herdr api schema`, official docs and source at tag `v0.9.5`; nothing in herdr was modified, so write-side behaviour is from docs and source, not from a live test).

- **An agent row is always a pane.** `agent list` is built by walking panes. Every reporting method requires a `pane_id` and fails with `pane_not_found` otherwise. There is no pane-less or "virtual" agent, and no TCP API: only a `0600` unix socket at `~/.config/herdr/herdr.sock`.
- **How rows appear today.** herdr finds a known agent process in the pane's foreground job and classifies the pane screen with a per-agent manifest. The Claude Code integration (v11) is one `SessionStart` hook that sends only the session id (`pane.report_agent_session`, for resume); Claude's state comes from the screen.
- **States.** Reportable: `idle`, `working`, `blocked`, `unknown`. Displayed: those plus `done` (idle and not yet viewed).
- **Extra detail.** Yes, display-only: `herdr pane report-metadata <pane> --source ID --display-agent TEXT --state-label STATUS=TEXT --token NAME=VALUE` (80 chars each). `display_agent` shows in the default sidebar row; `$task` / `$stage` tokens need a small `[ui.sidebar.agents] rows` config change.
- **Outside process.** Any same-user host process can report for any existing pane: `herdr pane report-agent <pane> --source ID --agent LABEL --state ... --seq N`, then `pane release-agent` on exit. `herdr agent ...` and `herdr api ...` cannot create agents. A custom-label agent is cleared when the pane returns to its shell prompt, so the pane must keep a foreground process.
- **`--remote` / `--machine`.** This is the "remote agents" feature: saved SSH machines merge agents from *another herdr server* into the list. It needs SSH to the target and herdr installed and running there, with the Worker started as a pane of that server. It can plausibly target a Sandbox (`sbx setup ssh` gives `ssh <name>.sbx`; a third-party plugin `dvdksn/sbx-herdr` does this), but it is heavy for v1.
- **Sandbox reaching the host socket.** Not viable: the socket can type into every host pane, so it must not be exposed to an untrusted Worker.
- **Worker in a host pane via `sbx run`/`sbx exec`.** Unaided, herdr sees `sbx` and shows no agent. Either launch with `HERDR_AGENT=claude` (documented wrapper hint; herdr then reads Claude's TUI through the pane, interactive Workers only), or have a host-side Coordinator component report state and Task/stage for the pane (works for headless Workers, keeps the socket on the host).
- **Notifications.** Automatic toast and sound when a background agent becomes `blocked` or finishes, for reported agents too; delivery is `[ui.toast] delivery` (this machine uses `terminal`). Explicit: `herdr notification show <title> [--body TEXT] [--sound none|done|request]`, limited to one per second and dropped if no client is attached.
- **Stability.** The socket API is documented and has a JSON Schema (`protocol 22`, `schema_version 1`), but herdr is pre-1.0 and changes quickly. No roadmap item for pane-less or sandboxed agents; issues #6498 and #4732 cover the sbx case.

Recommended for v1: one host pane per Worker plus a deterministic host-side reporter, with `notification show` as a fallback. Needs a short prototype in a scratch herdr session before it is relied on.
