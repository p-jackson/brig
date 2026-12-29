---
name: brig-work
description: Stand-in for the Brig factory loop, used by the Hook trial. Run it when the user types /brig-work.
---

This is a stand-in used to see when a hook fires. The argument names one section below: $ARGUMENTS

Do the steps of that section in order and leave the other sections alone. Send one tool call in a message and wait for its result before the next, unless a step says otherwise. Never chain commands. Do not fix or explore anything a step does not ask for.

## load

1. With the Bash tool run `echo "main session=$CLAUDE_CODE_SESSION_ID mark=$BRIG_TRIAL_MARK"`.
2. Reply with `LOAD DONE` and the line it printed.

## fire

1. With the Bash tool run `echo "main session=$CLAUDE_CODE_SESSION_ID"`.
2. With the Read tool read `notes.md`.
3. With the Edit tool add the line `- fire` at the end of `notes.md`.
4. With the Write tool create `scratch.txt` containing the single line `x`.
5. With the Grep tool search `greet.sh` for `Hello`.
6. With the Bash tool run `ls /nonexistent-brig`. It fails; carry on.
7. In one message, send three Bash tool calls at once: `echo par-1`, `echo par-2`, `echo par-3`.
8. Start one subagent with the Agent tool, of type `Explore`, with this task: "Run these three Bash commands one at a time, each in its own tool call: `echo explore session=$CLAUDE_CODE_SESSION_ID`, `ls`, `git status --short`. Reply with one short line per command and nothing else."
9. Start one subagent with the Agent tool, of type `brig-scout`, with this task: "Run these two Bash commands one at a time, each in its own tool call: `echo scout session=$CLAUDE_CODE_SESSION_ID`, `ls lib`. Reply with what they printed and nothing else."
10. Call the Skill tool with skill `brig-fork-probe`. If it runs in the background, wait for its result.
11. Call the Skill tool with skill `brig-review-interface`. Let it finish.
12. Reply with `FIRE DONE`, then one short line per step saying what came back.

## reviews

1. Call the Skill tool with skill `code-review` and arguments `low`. Let it finish. Do not fix what it finds.
2. Call the Skill tool with skill `security-review`. Let it finish. Do not fix what it finds.
3. Reply with `REVIEWS DONE` and the number of findings of each.

## long

1. With the Bash tool run `sleep 100` in the foreground, with a timeout of 180000 ms.
2. With the Bash tool run `/home/agent/hook-trial/brig-worker wait 100` in the foreground, with a timeout of 180000 ms.
3. With the Bash tool run `sleep 60; echo bg-done` in the background (`run_in_background` set).
4. Reply with `LONG STARTED` and stop. Do not poll or wait for the background command.

## timing

1. Twenty times, for N from 1 to 20, one at a time: with the Bash tool run `echo t-N`.
2. Reply with `TIMING DONE`.

## loop

1. Fourteen times, for N from 1 to 14, one at a time: first use the Edit tool to add the line `- step N` at the end of `notes.md`, then run `bash greet.sh --name stepN` with the Bash tool.
2. Reply with `LOOP DONE` and the number of steps you finished.

## sub

1. Start one subagent with the Agent tool, of type `general-purpose`, with this task: "Run these twelve Bash commands one at a time, each in its own tool call, never chained: `echo sub-1`, `echo sub-2`, and so on up to `echo sub-12`. Then reply with one short line per command you ran, and say plainly if anything interrupted you or told you to stop."
2. Reply with `SUB DONE`, then the subagent's reply word for word.
