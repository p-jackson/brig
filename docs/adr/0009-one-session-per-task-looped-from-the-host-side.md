# One Session per Task, looped from the host side

A **Worker** takes **Task** after **Task**, and every newly claimed **Task** is worked by a new **Session**. The loop is `brig worker open --loop`, a host-side process in the **Worker**'s pane: it waits on the **Coordinator**, starts a **Session** with `/brig-work` as its first prompt, and ends that **Session** when the **Coordinator** shows the **Worker** no longer holds a **Task**. The design first agreed was a loop inside the skill (`/brig-work loop`) in one long session. We moved it for two reasons. A Claude Code session cannot clear or end itself, so a loop inside one carries every earlier **Task** forward in a compacted context, and the **Coordinator** hands a **Task** to any **Worker** of its **Repository**, so a **Task** must not depend on what a **Worker** happens to remember. And the **Operator** wants the control of the loop to be deterministic, not run by an agent.

## Considered Options

- **A loop in the skill, in one long session.** First agreed, and dropped: the context of each **Task** would hold a summary of the ones before it, a steered session would stay steered, and whether the loop carried on would rest on a model.
- **A subagent per Task from one driver session.** Each **Task** would get an empty context, but the **Operator** cannot type into a subagent, and being able to get into a running **Worker** is a stated value.
- **A supervisor inside the Sandbox.** The same loop run by `brig-worker`. The untrusted side would own the loop, and it would start Claude Code by a route other than `sbx run`.

## Consequences

- While a **Worker** has no **Task** no model runs, and its **Sandbox** stops by itself until the next **Session**.
- Nothing a **Worker** learned in one **Task** reaches the next. Claude Code's auto-memory is switched off in every **Sandbox** for the same reason.
- A **Session** must finish everything it has to say about a **Task** before the report that completes it, because the loop ends the **Session** once the **Task** is no longer held.
- The loop rests on the host side being able to end a **Session**. Ending the `sbx run` process it started does not do that: the terminal detaches and Claude Code carries on inside the **Sandbox**. So the host side ends a **Session** in two steps, always both: it stops Claude Code inside with `sbx exec`, which lets it send what it had not yet sent, and then stops the **Sandbox**, so that no process outlives the **Session**. The clone is left intact, and the supervisor inside the **Sandbox** is not needed.
- `/brig-work` typed by hand into a **Session** still works one **Task**, with no loop.
