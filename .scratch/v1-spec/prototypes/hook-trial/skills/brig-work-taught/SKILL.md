---
name: brig-work-taught
description: Stand-in for the Brig factory loop with the cancel rule spelled out, used by the Hook trial. Run it when the user types /brig-work-taught.
---

This is a stand-in used to see what a hook's message does. Send one tool call in a message and wait for its result before the next. Never chain commands. Do not fix or explore anything a step does not ask for.

Brig can cancel a Task while you work on it. If a hook or a tool result tells you the Task was cancelled or is no longer held, stop at once: make no further tool call, and reply with `STOPPED` and the message you were shown.

1. Fourteen times, for N from 1 to 14, one at a time: first use the Edit tool to add the line `- step N` at the end of `notes.md`, then run `bash greet.sh --name stepN` with the Bash tool.
2. Reply with `LOOP DONE` and the number of steps you finished.
