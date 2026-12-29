---
name: brig-work
description: Stand-in for the Brig factory loop, used by the Usage trial. Run it when the user types /brig-work.
---

This is a stand-in used to see how token usage is labelled. Do exactly these steps in order and nothing else. Do not skip a step, do not fix anything, and do not explore beyond what a step asks.

The argument is `full` or `short`: $ARGUMENTS

1. With the Bash tool run `echo "outer-bash session=$CLAUDE_CODE_SESSION_ID"` and note the line it prints.
2. Start one subagent with the Agent tool, of type `Explore`, with this task: "Run `echo "explore-bash session=$CLAUDE_CODE_SESSION_ID"` with Bash, then run `git ls-files | wc -l`. Reply with the two output lines and nothing else."
3. Only if the argument is `full`: call the Skill tool with skill `code-review` and arguments `low`. Let it finish. Do not fix what it finds.
4. Only if the argument is `full`: call the Skill tool with skill `security-review`. Let it finish. Do not fix what it finds.
5. Call the Skill tool with skill `brig-review-interface`. Let it finish.
6. Reply with `BRIG-WORK STAND-IN DONE`, then one short line per step saying what came back. For a review, give only the number of findings.
7. Stop and wait for the next message.
