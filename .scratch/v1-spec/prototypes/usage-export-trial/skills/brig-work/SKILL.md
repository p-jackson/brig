---
name: brig-work
description: Stand-in for the Brig factory loop, used by the Usage export trial. Run it when the user types /brig-work.
---

This is a stand-in used to see how token usage is reported. Do exactly these steps in order and nothing else. Do not skip a step, do not fix anything, and do not explore beyond what a step asks. Wherever a step says "one at a time", send one tool call in a message and wait for its result before the next; never put two tool calls in one message and never chain commands.

The argument is `long` or `short`: $ARGUMENTS

1. With the Bash tool run `echo "outer-bash session=$CLAUDE_CODE_SESSION_ID"` and note the line it prints.
2. Only if the argument is `long`: in one message, start four subagents with the Agent tool, each of type `Explore`, numbered 1 to 4, each with this task (put its number in place of N): "Run these ten Bash commands one at a time, each in its own tool call, never chained and never two in one message: `echo explore-N session=$CLAUDE_CODE_SESSION_ID`, `git log --oneline`, `wc -l greet.sh`, `ls`, `cat README.md`, `git status --short`, `git branch --show-current`, `head -5 lib/format.sh`, `wc -l notes.md`, `echo explore-N done`. Reply with one short line per command and nothing else."
3. Start one subagent with the Agent tool, of type `brig-scout`, with this task: "Run `ls lib` with Bash and reply with the file names and nothing else."
4. Only if the argument is `long`: fourteen times, for N from 1 to 14, one at a time: first use the Edit tool to add the line `- step N` at the end of `notes.md`, then run `bash greet.sh --name stepN` with the Bash tool. That is twenty-eight tool calls, each in its own message.
5. Only if the argument is `long`: call the Skill tool with skill `code-review` and arguments `low`. Let it finish. Do not fix what it finds.
6. Only if the argument is `long`: call the Skill tool with skill `security-review`. Let it finish. Do not fix what it finds.
7. Call the Skill tool with skill `brig-review-interface`. Let it finish.
8. Reply with `BRIG-WORK STAND-IN DONE`, then one short line per step saying what came back. For a review, give only the number of findings.
9. Stop and wait for the next message.
