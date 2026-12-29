---
name: brig-review-interface
description: Stand-in for Brig's interface review skill, used by the Usage export trial.
---

This is a stand-in used to see how token usage is labelled. Do exactly this and nothing else:

1. Start one subagent with the Agent tool, of type `general-purpose`, with this task: "Read the file `greet.sh` in the current directory and reply with one sentence on whether its command-line options are clear. Read nothing else."
2. Reply with `REVIEW-INTERFACE STAND-IN DONE`, followed by the subagent's sentence.
