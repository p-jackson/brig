# Hook trial

The run behind [Hook trial](../../issues/36-hook-trial.md): a `PostToolUse` hook in a Sandbox's user-level Claude settings, with a stand-in for `brig-worker check-in`. Run on 2026-12-29 against sbx v0.57.0 and Claude Code 2.1.358 on Linux x86_64. Nothing here is product code. The findings are in the ticket's answer.

| Path | What |
| --- | --- |
| `hook/brig-check-in` | The stand-in hook. It logs each firing, then does what its mode file says: nothing, exit 2, exit 1, `additionalContext`, `decision: "block"`, `continue: false`, or hang. |
| `hook/brig-worker` | A stand-in `brig-worker wait` that sleeps. |
| `skills/`, `agents/` | The stand-in `brig-work` (one section per check), `brig-work-taught` (the loop with the cancel rule spelled out), `brig-fork-probe` (runs as a fork), `brig-review-interface`, and the `brig-scout` subagent type. |
| `scripts/install.sh` | Copies the files into the Sandbox and merges the hook into its Claude settings beside what `brig worker add` writes. |
| `scripts/mode.sh` | Sets what the hook does next, from the host. |
| `scripts/session.sh` | Drives a Session in a private tmux server. |
| `scripts/run-speak.sh` | One Session in which the hook speaks in the middle of a run, then the model is asked what it was shown. |
| `scripts/setup-repo.sh` | Run inside the Sandbox: the small repository the reviews read. |
| `data/log.jsonl` | Every firing the stand-in logged: its stdin, its environment's session id and `BRIG_` variables, and its own time. |
| `data/debug-hooks.txt` | The hook lines of each Session's Claude Code debug file, with the time each firing took. |
| `data/screens/` | The pane as text. `a` to `e` are the loading, firing, long-command and cost checks; `f` the main Session being told; `g` a subagent being told; `h` a failing hook, hooks switched off, and a hook that hangs. |
| `data/log-*.txt`, `data/transcript-*.txt` | For each `f` and `g` Session: the firings, and how the transcript carries the hook's text. |
| `data/settings.*.json` | The Sandbox's Claude settings file as sbx wrote it, after the merge, and at the end. |

`f0` ran before the cancel rule was moved out of `brig-work` into its own skill, so its model had read the rule; `f1` is the same run without it.

## Rerun

Changes sbx state and spends the subscription:

```
sbx create --name brig-hook-trial --memory 4g --cpus 2 --skills off \
  -e BRIG_WORKER_TOKEN=trial-token-not-secret -e BRIG_COORDINATOR_URL=http://host.docker.internal:1 claude
scripts/install.sh
sbx exec brig-hook-trial /home/agent/hook-trial/setup-repo.sh
scripts/session.sh start -- --model sonnet --debug-file /tmp/debug.log "/brig-work fire"
scripts/mode.sh log
scripts/run-speak.sh f1-exit2 loop sonnet exit2 main once 6
sbx rm --force brig-hook-trial; scripts/session.sh kill
```
