---
name: brig-fork-probe
description: Stand-in for a Brig skill that runs as a fork, used by the Hook trial. Use it only when a task names it.
context: fork
agent: general-purpose
---

This is a stand-in used to see when a hook fires. Do exactly this and nothing else:

1. With the Bash tool run `echo "fork session=$CLAUDE_CODE_SESSION_ID"`.
2. With the Bash tool run `ls lib`.
3. Reply with `FORK PROBE DONE` and what the two commands printed.
