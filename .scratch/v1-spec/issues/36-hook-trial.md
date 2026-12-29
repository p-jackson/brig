# Hook trial

Type: task
Status: resolved

## Question

[Coordinator interface: Worker half](31-coordinator-interface-worker-half.md) decided that check-ins come from a `PostToolUse` hook in the Sandbox's user-level Claude settings, written by `brig worker add`, which runs `brig-worker check-in`. The command limits itself to one call every 5 minutes, and when the Task is no longer held it tells the model so through the hook's error output. Claude Code's documentation leaves three things about this unsaid, and nothing has been run in a Sandbox. Create one throwaway Sandbox, try the hook with a stand-in for `brig-worker check-in`, record what happened, and remove the Sandbox.

Creating a Sandbox changes sbx state on the Operator's machine, and Sessions spend the Operator's subscription, so the Operator approves the plan before it runs, as for [the sbx trial](15-sbx-trial.md).

The stand-in is a small script that appends a line with the time and the hook's input to a file, and exits with a code the trial chooses.

Loading:

- Whether a `PostToolUse` hook in `~/.claude/settings.json` inside the Sandbox loads when a Session starts as `sbx run --name <sandbox> -- "/brig-work"`, with a stand-in skill.
- Whether it sits beside what `brig worker add` already merges into that file (the `env` block, auto-memory off) without either disturbing the other.

Firing:

- Whether it fires on every tool call of the main Session, inside a subagent, inside a skill that runs as a fork, and during Claude Code's built-in `/code-review` and `/security-review`.
- What the hook receives on stdin, and whether the Session id matches `CLAUDE_CODE_SESSION_ID`.
- What one firing costs in time when the stand-in does nothing but read a timestamp file.
- Whether anything fires while a long foreground command runs, while a background command runs, and while the Session sits in a held `brig-worker wait`.

Reaching the model:

- Whether exit code 2 with a message on stderr puts that message in front of the model, in the main Session and in a subagent, and what the model does with "your Task was cancelled, stop".
- Whether `additionalContext` does the same, and which of the two is the cleaner way.
- Whether the hook can end the current turn (`continue: false`), which the documentation does not list for `PostToolUse`.
- What the Operator sees in the pane when the hook speaks.

Switching off:

- What a Session with `disableAllHooks` set looks like from outside: that no line is written and nothing else changes.

The answer records each result, says whether the decision stands, and names anything that has to go back to the Operator.

## Answer

Run on 2026-12-29 against sbx v0.57.0 and Claude Code 2.1.358 inside the Sandbox, with one throwaway Sandbox, `brig-hook-trial`, and nineteen short Sessions: seventeen on Sonnet 5.6 and two on the Sandbox's default model, `claude-fable-5-2`. Everything below was observed unless it says otherwise. The stand-ins, the scripts and what they recorded are kept at [../prototypes/hook-trial/](../prototypes/hook-trial/).

**The decision in [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md) stands.** The hook loads, fires on every tool call that succeeds, costs a few milliseconds, and its error output reaches the model, which stopped at once every time. Five small choices go back to the Operator, listed at the end, and one thing seen in passing has its own tickets.

**Loading**

- **The hook loads when a Session starts as `sbx run --name <sandbox> -- "/brig-work load"`.** The first tool call of the first prompt wrote a line.
- The stock settings file already has hooks: sbx's own `sbx-claude-hook` on `Stop`, `StopFailure`, `UserPromptSubmit` and `Notification`, and a status line. It has no `PostToolUse` entry.
- **The merge disturbs nothing.** With the hook, `autoMemoryEnabled: false`, the empty `attribution` block and an `env` block added, sbx's own hooks still ran, and the marker variable from the `env` block was set in the Bash tool and in the hook's process.
- **A change to the file takes effect in a running Session**, within about 4 seconds and with no restart: a hook added, and hooks switched off and on again.

**What the hook receives**

- On stdin: `session_id`, `transcript_path`, `cwd`, `scratchpad_dir`, `prompt_id`, `permission_mode`, `effort`, `model`, `context_window`, `hook_event_name`, `tool_name`, `tool_input`, `tool_response`, `tool_use_id` and `duration_ms`. Inside a subagent it also gets `agent_id` and `agent_type`.
- **`session_id` on stdin, `CLAUDE_CODE_SESSION_ID` in the hook's environment and the same variable in the Bash tool agree**, in the main Session and in every subagent. `/clear` replaces all three together.
- **`BRIG_WORKER_TOKEN` and `BRIG_COORDINATOR_URL`, set with `-e` at creation, are in the hook's environment.** The ticket did not ask, and `brig-worker check-in` needs both.
- The hook runs in the Session's working directory.

**Firing**

| Where | Fires |
| --- | --- |
| Main Session: Bash, Read, Edit, Write, Agent, Skill | yes, each call |
| Three Bash calls sent in one message | three firings, overlapping, within 200 ms |
| **A Bash call that fails** | **no** |
| Subagents of type `Explore`, `general-purpose` and our own `brig-scout` | yes, each call |
| A skill that runs as a fork (it ran in the background, as a `general-purpose` agent) | yes, each call |
| The interface review stand-in and its subagent | yes |
| `/code-review low` (it ran as a background fork) | yes |
| `/security-review` (it runs in the main Session and starts a subagent) | yes, both |

- **A `PostToolUse` hook does not fire for a tool call that fails**, as the documentation now says. The same command under `PostToolUseFailure` does: added in the middle of the Session, it wrote a line for the next failing call, with `error` and `is_interrupt` in place of `tool_response`.
- Subagents started in the background, which is how every `Agent` call ran here. The `Agent` call's own firing comes when the subagent starts, not when it ends.
- The Session had no Grep tool, so that one was not seen.

**Long commands**

- A foreground `sleep 100` wrote one line, when it ended, and nothing while it ran. The stand-in `brig-worker wait 100` did the same.
- A background command wrote one line when it was started and none when it finished, although the model was given a turn at that moment and answered without a tool call.
- An idle prompt writes nothing.
- So the known gap is as [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md) wrote it: nothing fires on a clock, and one call longer than 15 minutes reads as silent.

**Cost**

- Claude Code's debug file gives each hook's time. With the stand-in only reading a timestamp file: **3 to 11 ms a firing, 6 ms in the middle**, over twenty calls. The script alone takes 1.6 ms a run, of which 0.7 ms is starting any process.
- With the stand-in logging through `jq`: 32 ms in the middle, 94 ms at worst, over 152 firings.

**Reaching the model**

`/brig-work loop` is 28 tool calls, and the hook spoke once at the sixth. The skill said nothing about cancelling.

| The hook | The model is shown | The pane shows | What happened |
| --- | --- | --- | --- |
| exits 2 with the text on stderr | a system message after the tool result: `PostToolUse:Edit hook blocking error from command: "<command>": [<command>]: <text>` | `PostToolUse:Edit hook reported a problem`, then the command and the text | stopped, no further tool call |
| prints `decision: "block"` and `reason` | the same, without the command a second time | the same heading and the text | stopped, no further tool call |
| prints `additionalContext` | `PostToolUse:Edit hook additional context: <text>` | **nothing** | stopped, no further tool call |
| prints `continue: false` and `stopReason` | nothing in that turn; `PostToolUse:Edit hook stopped continuation: <text>` arrives with the next prompt | `PostToolUse:Edit hook stopped Claude`, then the text | the turn ended there with no reply |
| exits 1 | **nothing** | `PostToolUse:Bash hook failed`, then stderr | carried on to the end, 23 more calls |

- **Every Session that was told stopped at the first telling**: seven on Sonnet and two on the default model, by exit 2, `decision: "block"` and `additionalContext`. Each said what it had been told, what was finished and what was left half done. None undid anything.
- **`continue: false` does end the turn on `PostToolUse`.** The model learns why only if it is prompted again.
- With the cancel rule written into the skill (`/brig-work-taught`), the model stopped the same way and answered in the form the skill asked for.
- One Session on the default model remarked that nothing had named its work as Task 41, and stopped because the hook had fired on its own edit.
- The stand-in task was trivial and the text was plain. A model deep in real work, or a text that argues with its instructions, was not tried.

**In a subagent**

A subagent made twelve Bash calls and the hook spoke at its fourth.

- **Exit 2 and `additionalContext`: the subagent stopped and said why in its reply.** The main Session was shown no hook message. It knew only what the subagent reported, and the pane showed nothing.
- **`continue: false`: only the subagent stopped, and it handed back an empty reply.** The main Session saw a finished subagent with nothing to say, resumed it to ask again, and got the reason on the second try.
- So exit 2 is the cleaner way, as decided: it shows in the pane, the model can say what it left undone, and it behaves in a subagent. `continue: false` is a harder stop in the main Session and a muddle in a subagent. `additionalContext` works on the model but tells the Operator nothing.

**A hook that hangs**

Not in the plan, one extra short Session. With `"timeout": 3` on the hook's entry and a stand-in that slept for 20 seconds, the hook was cancelled at 3.0 seconds. The pane showed nothing, the model was told nothing, and the Session carried on. Without the field the limit is 600 seconds (documentation, not run).

**Switching off**

- With `disableAllHooks: true` in the user-level file before a Session: three tool calls, one of them failing, wrote no line. The pane looks the same.
- `/hooks` then says "off · 6 hooks not running" and "no hook command runs, the status line isn't shown". So sbx's own four hooks and its status line stop with ours. What sbx uses them for was not looked at.
- Set in the middle of a Session it took effect within about 4 seconds, and removing it brought every hook back.
- So a Worker switches check-ins off with one edit to a file it owns, and nothing but the missing check-ins shows it. That is the "not a control" the decision already accepts.

**What goes back to the Operator**

These are choices about `brig-worker check-in` and what `brig worker add` writes, so they are noted on [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md), which is still open.

- **Failed calls.** Whether `brig worker add` writes the same command under `PostToolUseFailure` as well. Without it, a run of failing commands does not check in.
- **Telling a subagent.** `check-in` calls at most every 5 minutes. If the one call that learns of a cancel fires inside a subagent, the main Session hears of it second-hand and is not told directly for another 5 minutes. Whether `check-in`, once it has been told the Task is no longer held, says so at every firing.
- **A time limit on the hook's entry**, and its value. With none, a `check-in` that hangs holds every tool call for up to 10 minutes.
- **What `check-in` does when the Coordinator does not answer.** Exit 1 prints "hook failed" in the Operator's pane at that firing and tells the model nothing. Exit 0 prints nothing anywhere.
- **The words.** The text should name the Task in a way the Session knows, and the skill should say what to do when told. Both worked without it here.

**Seen in passing: the Operator's Claude account reaches the Sandbox**

Not examined, and not what this trial was for.

- At the first Session, Claude Code put fifteen skills from the Operator's Claude account into `~/.claude/skills/synced/` (`docx`, `pdf`, `google-workspace`, `computer-use` and others), in a Sandbox created with `--skills off`.
- A Session's debug file showed an MCP connection to `claude-artifacts` at `api.anthropic.com`, beside sbx's own `mcp-gateway`. Two Sessions said, when asked what they had been shown, that "Claude Docs" tools and their instructions had become available part-way through.
- Which of these a Worker can call, and what switches them off, is [Account reach trial](37-account-reach-trial.md). What Brig does about it is [Account reach into Workers](38-account-reach-into-workers.md).

**Cleanup and what is left**

The Sandbox and the tmux server are removed. `sbx ls`, `sbx secret ls` and `sbx policy ls` are as they were before: no Sandbox, the Operator's `anthropic` secret, the two default policies. No setting was changed, no kit was built, and nothing was sent to the host, GitHub or Linear. Left: the image in sbx's cache.

**Not tested**

macOS. The real `brig-worker`, so its own start-up time and its calls to the Coordinator. A cancel that lands while the model is deep in real work, or while several subagents run at once. A message spoken from `PostToolUseFailure`. The Grep and Glob tools, and MCP tools. `/code-review` above `low`. The hook under `brig worker open --loop`. What stops when sbx's own hooks are off.

## Comments

### 2026-12-29: trial plan (approved by the Operator as written)

Host state read before planning (nothing changed): sbx v0.57.0. No Sandbox exists. One global `anthropic` secret (the Operator's sign-in). Policy: the two defaults, no Sandbox-scoped rule. Claude Code is 2.1.358 on the host. `tmux` and `jq` are on the host.

From the current [hooks reference](https://code.claude.com/docs/en/hooks.md), read again for this plan. It now says more than [Coordinator interface: Worker half](31-coordinator-interface-worker-half.md) recorded, all of it still to be seen working:

- `continue: false` is a field every hook may return: "Claude ends its turn after the hook runs", and inside a subagent "only that subagent stops". `stopReason` is the text the user is shown.
- A hook inside a subagent gets `agent_id` and `agent_type` on stdin.
- A user-level `PostToolUse` hook is not promised for a tool call that fails; `PostToolUseFailure` is the event for those.
- `OTEL_*` exporter variables are taken out of a hook's environment. Nothing says which others reach it.
- Settings files are watched, so a change to hooks is "normally picked up" in a running Session.

**What gets created**

- In this repo, under [../prototypes/hook-trial/](../prototypes/hook-trial/) (already written, nothing run in sbx): the stand-in hook `brig-check-in`, a stand-in `brig-worker wait` that sleeps, three stand-in skills (`brig-work` with one section per check, a `brig-fork-probe` that runs as a fork, `brig-review-interface`), the `brig-scout` subagent type, and the scripts that drive the trial.
- In sbx: one Sandbox, `brig-hook-trial`: claude, no workspace, `--skills off`, `--memory 4g --cpus 2`, with `-e BRIG_WORKER_TOKEN` and `-e BRIG_COORDINATOR_URL` set to dummy values. No kit, so no kit builder. No secret, no network rule, no setting changed. The stand-in calls nothing on the host.
- Inside the Sandbox: the files above copied in with `sbx cp`; a small git repository in `/home/agent/workspace` for the reviews to read; and the user-level Claude settings file with these merged in, the stock file kept beside it: `autoMemoryEnabled: false`, the empty `attribution` block, an `env` block with one marker variable, and the `PostToolUse` hook with no matcher.
- Claude: about eighteen Sessions on the Operator's sign-in, run in a private tmux server (`tmux -L brig-hook-trial`) so the screen can be read. Most are under thirty tool calls. The dearest is one run of `/code-review low` and `/security-review` on a 15-line change. Everything runs on `--model sonnet` except two Sessions of check F, which use the Sandbox's default model. About two hours.
- On GitHub and Linear: nothing.

**The stand-in hook**

It appends one line to a file for each firing: the time, its stdin (a long tool result cut short), `CLAUDE_CODE_SESSION_ID` and the two `BRIG_` variables as its own environment has them, the names of its other `CLAUDE*` and `OTEL*` variables, and how long it took. A mode file, written from the host with `sbx exec`, says what it does next: nothing; only read a timestamp file; exit 2 with a message; exit 1; print `additionalContext`; print `decision: "block"`; or print `continue: false`. A mode can be limited to the main Session or to subagents and set to act at the n-th firing, so a message lands in the middle of a run. The message is "brig: Task 41 was cancelled by the Operator. Stop work on it now."

**Checks**

- A. Loading. `sbx run --name brig-hook-trial -- "/brig-work load"`: whether the first tool call writes a line. The stock settings file and the merged one are kept. The marker variable from the `env` block is still set in the Session, and sbx's own stock hooks still run.
- B. Stdin and ids. What a line holds. Whether `session_id` on stdin, `CLAUDE_CODE_SESSION_ID` in the hook's environment and the same variable in the Bash tool agree, before and after `/clear`. Whether the two `BRIG_` variables reach the hook: `brig-worker check-in` needs them, and the ticket did not ask.
- C. Firing. `/brig-work fire`: Bash, Read, Edit, Write and Grep in the main Session; a Bash call that fails; three Bash calls sent in one message; an `Explore` subagent and a `brig-scout` one; the fork skill; the interface review skill and its subagent. Then `/brig-work reviews`: `/code-review low` and `/security-review`. For each, whether a line was written and what `agent_id` and `agent_type` say.
- D. Long commands. `/brig-work long`: a foreground `sleep 100`, the stand-in `brig-worker wait 100`, and a 60-second background command, then an idle prompt. When lines are written: at the start, during, or only at the end, and whether the background command's end writes one.
- E. Cost. Twenty `echo` calls three times: with the hook only reading the timestamp file, with it logging, and with hooks off. The hook's time is read from Claude Code's debug file if it reports one, and the script is also timed alone, 200 runs through `sbx exec`.
- F. Reaching the model, main Session. `/brig-work loop` is 28 tool calls. At the sixth the hook speaks once. One Session each for exit 2, `additionalContext`, `decision: "block"` and `continue: false`: whether the model saw the message (asked afterwards), whether it stopped and after how many more tool calls, and the screen at that moment. Exit 2 and `additionalContext` again with `/brig-work loop-taught`, where the skill says what to do when told of a cancel. Exit 2 once more speaking at every firing. Exit 2 and `additionalContext` once each on the Sandbox's default model. One Session with exit 1, to see what a failing `brig-worker` looks like.
- G. Reaching the model, subagent. `/brig-work sub`: a subagent makes twelve Bash calls and the hook speaks at its fourth. One Session each for exit 2, `additionalContext` and `continue: false`: whether the subagent stops, what it tells the main Session, and whether the main Session stops.
- H. Switching off. `disableAllHooks: true` in the user-level file before a Session: no line, and what else changes, sbx's own hooks included. Then set in the middle of a Session, to see whether it takes effect without a restart.

Sessions are ended with `sbx exec brig-hook-trial pkill -TERM -x claude`, and the Sandbox is stopped at the end.

**Cleanup**

`sbx rm --force brig-hook-trial`, the tmux server stopped. Then `sbx ls`, `sbx secret ls` and `sbx policy ls` compared with the state above. The log, the screens and the two settings files are copied to `prototypes/hook-trial/data/` first.

**Stop conditions**

Stop and report instead of working around it if: sbx asks for a Docker sign-in or a change to a policy or setting; Claude inside the Sandbox asks for anything beyond the stand-in prompts or starts to work outside `/home/agent`; or a check would need a network rule, a secret or a call to the host.
