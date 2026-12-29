# Checks and Self-review run inside the Worker and are never re-run on the host side

A **Change**'s checks and its **Self-review** run inside the **Worker**'s own **Sandbox**, and the **Coordinator** accepts the results as reported: it verifies that each **Stage** was reported in order with the right shape, and never that the report is true. We chose this because the loop exists to raise quality and let the **Operator** be hands-off, not to guard the machine. What protects the **Operator** is elsewhere: nothing merges without them, and a **Worker** that follows the loop opens a waiting change only when they approve it on the board. A **Worker** that ignores the wait can still push ([Workers push and open their own pull requests](0007-workers-push-and-open-their-own-pull-requests.md)).

## Considered Options

- **Re-run the checks on the host side.** Running a branch's tests is running untrusted code, which is what the **Sandbox** exists to contain.
- **Re-run the checks in a second, clean Sandbox the host side controls.** It would make "checks passed" a fact, not a claim, but it needs the **Coordinator** to create and drive **Sandboxes**, which is out of scope for v1, and it would not cover the reviews, which are judgement and cannot be checked by re-running.

## Consequences

- A **Verdict** of "open the pull request" is the **Worker**'s recommendation, not an authorisation. A misbehaving **Worker** can report clean checks and reviews that never ran.
- The board must present checks and **Self-review** results as the **Worker**'s own account.
- CI on GitHub is the first independent run of a **Change**'s checks.
