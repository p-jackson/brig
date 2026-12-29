# Approve exists only on the board

Approving a change that is waiting for the **Operator** can be done only on the board. The host CLI has no approve command. The **Lead** reads text written by untrusted **Workers** and drives the host CLI, so a **Lead** that had been steered by that text could otherwise approve on the **Operator**'s behalf. Approve is the one **Host side** decision that tells a waiting **Worker** to open its pull requests, so it is kept where only the **Operator** acts. It guards against a steered **Lead**. A **Worker** that ignores the wait is a separate matter, accepted in [Workers push and open their own pull requests](0007-workers-push-and-open-their-own-pull-requests.md).

## Considered Options

- **An approve command in the host CLI, with the Lead's skills told never to use it.** Keeps everything in one tool, but the only guard is an instruction to the agent that is being steered.
- **An approve command that asks for confirmation on a terminal.** A weaker version of the same guard: an agent can supply a terminal.

## Consequences

- The board is not only for watching: it must let the **Operator** act on a **Verdict**, and it needs its own session that only the **Host side** can start.
- The link that starts a board session is never handed to whoever asked for it. The **Coordinator** opens the **Operator**'s browser itself, because a **Lead** that was given the link could approve with it. So the board cannot be opened over SSH or on a machine with no browser. A **Lead** that edits the **Coordinator**'s database directly is not guarded against.
- Send back, reject, guidance and release stay in the host CLI and are open to the **Lead**, because none of them tells a **Worker** to open anything.
- An **Operator** working only in a terminal still has to open the board to approve.
