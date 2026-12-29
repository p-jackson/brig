# herdr trial

Type: task
Status: resolved
Blocked by: 12

## Question

[herdr integration](12-herdr-integration.md) decided that a Worker shows in herdr's agents list because `brig worker open` starts `sbx` with `HERDR_AGENT=claude` and names the row after the Worker, and that Brig never reports a state. The mechanism is from herdr's documentation and source; nothing was run. Check the facts below with one throwaway Sandbox, record what happened, and remove it. The decision stands unless a check contradicts it; if one does, say which part and reopen that ticket.

Run it in a scratch herdr session (`herdr --session <name>`), so the Operator's own session and its panes are left alone. Creating a Sandbox changes sbx state on the Operator's machine, so the Operator approves the plan before it runs, as for [the sbx trial](15-sbx-trial.md). [Wire protocol trial](21-wire-protocol-trial.md), [Provisioning trial](22-provisioning-trial.md) and [GitHub hand-in trial](23-github-hand-in-trial.md) also need a throwaway Sandbox, so they may share a session.

The hint:

- Whether `HERDR_AGENT=claude sbx run ...` in a pane gives a Claude row in `herdr agent list`. Without the variable the pane should show no agent; confirm that first.
- Whether it still works when a parent process holds the pane's foreground and starts `sbx` as its child with the variable only in the child's environment. This decides whether `brig worker open` must replace itself with `sbx` or may stay running above it.

States, read through `sbx`:

- Working during a turn, idle at the prompt, and blocked when Claude asks a question or shows a permission dialog. Record which rule matched each time (`herdr agent explain`).
- That a blocked or finished Worker in a background tab raises the toast the Operator already gets for other Claude panes, with their `terminal` delivery, and what name the toast uses.
- What the row says during a long-running shell command inside the session, standing in for a Worker's blocking wait on the Operator.

The name:

- `herdr pane report-metadata --display-agent <worker>` against `herdr agent rename`: which one shows in the default sidebar row, and whether either disturbs state detection. Pick one.
- When the call can be made: before `sbx` takes the foreground, or only after the row exists.
- Whether the name survives `/clear`, leaving and reopening the session in the same pane, and a herdr server restart.

Endings:

- What happens to the row when the session ends and the pane is back at its shell prompt.

For the record, not a check that can fail the decision: whether `herdr agent read` and `herdr agent prompt` work on the row, since the Lead's skills tell it not to use them on Worker panes.

Not part of this trial: `herdr pane report-agent`, saved SSH machines, or the third-party plugin.

Facts from [Sandbox reuse](16-sandbox-reuse.md) that bear on this:

- `brig worker open <name> --loop` keeps a host-side `brig` process in the pane and starts a new `sbx run` for each Task, ending it when the Task is no longer held. So in loop mode `brig` must stay running above `sbx`: the second check under "The hint" decides whether the loop can show in herdr at all, not only how `brig worker open` is written.
- Add to the checks: two `sbx run`s one after the other under one parent process in the same pane. What the row shows while the parent waits between them with no Claude screen, whether the row and its name survive from one to the next, and whether the naming call has to be made again for each.

## Answer

Run on 2026-12-28 against herdr 0.9.5 (Claude manifest 2026.10.11.1), sbx v0.57.0 and Claude Code 2.1.358 inside the Sandbox, with one throwaway Sandbox (`brig-herdr-trial`, claude, clone mode) in a scratch herdr session of the same name. Everything below was observed, not read. **No check contradicts [herdr integration](12-herdr-integration.md); the decision stands.** The naming call is `herdr pane report-metadata --display-agent`.

**The hint**

- Without the variable, `sbx run --name …` in a pane gives no agent row. The pane's foreground process is `sbx`.
- `HERDR_AGENT=claude sbx run --name …` gives a Claude row within a few seconds. Claude's terminal title passes through `sbx` unchanged.
- **The hint works from a child.** A parent script held the pane's foreground as the process group leader, without the variable, and started `sbx` as its child with the variable only in the child's environment: same row, same detection. So `brig worker open` may stay running above `sbx`, and loop mode can show in herdr. Replacing itself with `sbx` (`exec`) also works and is not needed.

**States, read through `sbx`**

| On screen | State | Rule from `herdr agent explain` |
| --- | --- | --- |
| At the prompt | idle | `live_prompt_box` |
| During a turn, including a 50-second shell command | working | `osc_title_working` |
| A question (`AskUserQuestion`) | blocked | `live_blocked_form` |
| A permission dialog | blocked | `bash_permission_prompt` |

- A turn that ends while its tab is in the background shows as "done" until viewed, as for any Claude pane.
- A long-running command inside the session reads as working for its whole length, so a Worker's blocking wait on the Operator will too, as the decision expected.
- sbx starts Claude with permissions bypassed, and `-- --permission-mode default` did not change that (extra arguments are appended). The permission dialog above was produced by cycling the mode by hand inside the session. A Worker started the normal way does not show permission dialogs.

**Toasts**

- With the Worker's tab in the background, a finished turn raised `claude finished: repo · 1 · 1` and a question raised `claude needs attention: repo · 1 · 1` (agent, workspace, workspace number, tab), each sent to the client's terminal as an OSC 9 notification.
- **The toast always says "claude".** Neither naming call changes it. With several Workers the Operator tells them apart by workspace and tab, not by Worker name.
- The sequence was captured from a second client on a pty that presented itself as the Operator's terminal (ghostty). A client inside tmux was sent nothing, although herdr answered "shown". How ghostty displays it was not observed.

**The name**

| | `pane report-metadata --display-agent api-2` | `agent rename api-2` |
| --- | --- | --- |
| Sidebar row | `api-2` | `api-2` |
| `agent list` | `display_agent: api-2`, `agent` stays `claude` | `name: api-2`, `agent` stays `claude` |
| State detection | unchanged | unchanged |
| Before `sbx` takes the foreground | accepted, and shows as soon as the row appears | refused (`agent_not_found`) |
| `/clear` | kept | kept |
| Session ends, pane back at its shell | kept on the pane | cleared |
| Reopened in the same pane | shows again with no new call | gone |
| herdr server restart | lost | lost |
| Works as a CLI target (`herdr agent prompt api-2`) | no | yes |

- **Pick: `pane report-metadata --display-agent <worker>`**, made once before `sbx` starts. When both are set, the sidebar shows the display name.
- The display name stays on the pane after the session ends, so a plain `claude` started later in that pane would carry the Worker's name. `brig worker open` should clear it on the way out (`--clear-display-agent`).
- After a herdr server restart the pane comes back as a fresh shell with its old pane id and no name. The session is gone with it, so the next `brig worker open` makes the call again anyway.
- `--seq` is optional. Without it each report is applied in order. With it, a report whose number is not higher than the last is dropped silently with exit 0, and the count starts again after a server restart. Either leave it out or use a clock.

**Endings**

- When the session exits and the pane is back at its shell prompt, the row is gone within about three seconds.

**The loop: two `sbx run`s under one parent**

- The row and its display name carry over from the first session to the second with no repeated call.
- While the parent waits between them, the row keeps its last state for about 30 seconds and then disappears until the next session starts. `herdr agent explain` then reports no detected agent.
- If `agent rename` was also made during the first session, the row stays through the wait instead, as `api-2` with state "unknown", and that name carries into the second session. This is the one use `agent rename` has here: keeping a row for an idle Worker. Whether v1 wants that row is a choice for the host CLI.
- A session whose `sbx` was stopped mid-turn goes from working to "done", the change that raises a "finished" toast in a background tab, then follows the same 30 seconds. The Sandbox stopped soon after, as in [the sbx trial](15-sbx-trial.md), and the next `sbx run` started it again.

**For the record**

- `herdr agent read` and `herdr agent prompt` both work on the row, by pane id and, after `agent rename`, by name. Nothing in herdr stops the Lead from using them; only its skills do.

**Found on the way**

- **Claude's sign-in is global.** After the Operator ran `/login` in one Sandbox, `sbx secret ls` showed a global `anthropic` secret ("oauth configured"). It outlived that Sandbox, and the trial Sandbox started signed in with no first-run screens. Every Sandbox on the machine shares it. [Worker provisioning](10-worker-provisioning.md) says nothing about Claude's own credential.
- **A workspace under `/tmp/claude-<uid>/` breaks Claude Code inside the Sandbox.** The clone sits at the same path as on the host, which leaves `/tmp/claude-1000` owned by root inside, and Claude refuses to start ("Temp directory … is owned by uid 0"). `sbx run -e CLAUDE_CODE_TMPDIR=<dir>` got round it. It matters to any trial that keeps its throwaway repo in a Claude Code scratchpad, not to real Repositories.
- A named herdr session shares the Operator's config and plugins. The scratch session's focus events wrote into the `local.last-workspace` plugin's state.

**Cleanup and what is left**

The Sandbox, the scratch herdr session, its tmux server and the empty `~/.config/herdr/sessions/` directory are removed. `sbx ls` shows only `brig-wire-trial`, which belongs to [Wire protocol trial](21-wire-protocol-trial.md). `sbx policy ls` and the settings are as before. Left: the global `anthropic` secret, which is the Operator's own sign-in. The plugin's "previous workspace" entry had been overwritten with the scratch session's `w1` and was set back to `w4`, the Operator's only other workspace.

**Not tested**

Claude's first-run and sign-in screens (the sign-in was already in place); how the Operator's terminal displays the toast; herdr's sounds; the real `brig` binary in place of the stand-in script; more than one Worker pane at a time.

## Comments

### 2026-12-28: trial plan (approved by the Operator and run; the Operator signed in to Claude in a Sandbox of their own first, so no sign-in happened in the trial)

Host state read before planning (nothing changed): herdr 0.9.5, one session (`default`, the Operator's, four Claude panes), no `~/.config/herdr/sessions/` directory. sbx v0.57.0, no Sandboxes, no stored secrets, default policy, default settings. No `ANTHROPIC_API_KEY` and no `SSH_AUTH_SOCK` in this shell. `herdr --session brig-herdr-trial status` resolves to its own socket, `~/.config/herdr/sessions/brig-herdr-trial/herdr.sock`, so every herdr call in the trial goes through a wrapper that unsets the inherited `HERDR_*` variables and passes `--session brig-herdr-trial`.

**What gets created**

- In the session scratchpad (outside this repo): a throwaway git repo with one commit; a shell script standing in for `brig worker open` (it holds the pane's foreground and starts `sbx run` as a child with `HERDR_AGENT=claude` only in the child's environment; a loop form runs two `sbx run`s with a wait between); logs.
- In herdr: one named session, `brig-herdr-trial`, with one workspace and two tabs. Its client runs inside a private tmux server (`tmux -L brig-herdr-trial`) so the sidebar can be read as text and the bytes the client sends to its terminal (the toast) can be logged. The Operator's `default` session is never targeted. The named session reads the Operator's `config.toml` (nothing is written to it) and may fire the `local.last-workspace` plugin's hook for its own workspace.
- In sbx: one Sandbox, `brig-herdr-trial` (claude, clone mode on the throwaway repo, no kit, no SSH agent, `--memory 4g --cpus 2`), created with `sbx create` and then attached with `sbx run --name`, as `brig worker add` and `brig worker open` would. No policy rule, no setting change, no GitHub secret.
- Claude: the Sandbox has no Anthropic credential, so Claude Code inside it needs one sign-in (`/login`) by the Operator, then about a dozen short prompts on the Operator's account ("run `sleep 60`", "ask me a question"). Where sbx keeps that sign-in is not documented; it is checked after the trial and reported, not removed without asking.
- On GitHub: nothing. In this repo: only this ticket's answer.

**Checks**

- A. The hint. `sbx run --name …` with no variable: expect no agent row. `HERDR_AGENT=claude sbx run --name …`: expect a Claude row. Then the stand-in script as the pane's foreground with the variable only on its `sbx` child, and the same with `exec` for comparison.
- B. States. Idle at the prompt; working during a turn; blocked on a question (`AskUserQuestion`); blocked on a permission dialog if one can be produced (sbx starts Claude with permissions bypassed and appends extra arguments, so this may not be possible; recorded either way); the row during a 60-second shell command. `herdr agent explain` each time. Also what the row shows on Claude's first-run screens and the sign-in screen.
- C. Toasts. Worker pane in a background tab; make it finish a turn and then ask a question; find the notification sequence in the client's logged output and record its text and the name it uses. The Operator's real terminal is not involved, so this shows that herdr raises the toast and with what words, not how the desktop shows it.
- D. The name. `pane report-metadata --display-agent api-2` against `agent rename api-2`: what the sidebar row, `agent list` and `agent explain` show for each, and whether state detection changes. Each call made before `sbx` takes the foreground and again after the row exists. Then `/clear`, leaving and reopening the session in the same pane, and a stop and start of the scratch herdr server.
- E. Endings. The row after the session exits and the pane is back at its shell prompt.
- F. The loop. Two `sbx run`s one after the other under one parent: the row while the parent waits between them, whether the row and name carry over, whether the naming call must be repeated.
- G. For the record: `herdr agent read` and `herdr agent prompt` on the row.

**Cleanup**

`sbx rm --force brig-herdr-trial`; stop and delete the herdr session `brig-herdr-trial` (checking `status` names the scratch socket before the stop); kill the private tmux server. Then compare `sbx ls`, `sbx secret ls`, `sbx policy ls`, the sbx settings and `herdr session list` with the state above. The claude image stays in sbx's cache, as after the sbx trial.

**Stop conditions**

Stop and report instead of working around it if: any herdr call would have to target the `default` session; sbx asks for a Docker sign-in or a global policy or setting change; the sign-in needs anything stored outside the Sandbox that the Operator has not agreed to; or Claude inside the Sandbox asks for anything beyond the prompts above.
