---
name: brig-work
description: Stand-in for the Brig factory loop, used by the provisioning trial. Run it when the user types /brig-work.
---

This is a stand-in used to test that a kit-bundled skill can be the first prompt of a session.

Do exactly this and nothing else:

1. Run `brig-worker mark` with the Bash tool and note the line it prints.
2. Reply with one line: `BRIG-WORK STAND-IN READY`, followed by the line from step 1.
3. Stop and wait for the next message. Do not read files, do not explore the repository.
