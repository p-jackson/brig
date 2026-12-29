# Provisioning leftovers

Type: grilling
Status: resolved

## Question

[Provisioning trial](22-provisioning-trial.md) contradicted no decision but left three small ones open. Settle each.

- **How the host side ends a Session.** Ending the `sbx run` process only detaches the terminal; Claude carries on inside. Two ways work and leave the clone intact: stopping Claude inside (`sbx exec <sandbox> pkill -TERM -x claude`, after which `sbx run` returns by itself), or `sbx stop <sandbox>` (everything inside is killed, and the next Session pays 3 to 4 seconds to start the Sandbox). Which one `brig worker open --loop` uses, and whether `brig worker open` ends any Claude process left in the Sandbox before it starts a Session, since a closed pane leaves one running for up to 30 seconds.
- **A network rule for `api.linear.app`.** sbx's default policy denies it. Whether the Operator adds a global rule once, beside the per-team keys, or `brig worker add` adds one for each Sandbox, and what `brig task add` warns about.
- **Stale memory files.** With auto-memory off a Session does not read the memory directory, but one told to remember something still wrote to it. Whether `brig-worker` deletes it when it resets the clone, or it is left as part of "everything outside the clone stays".

Facts from the trial that bear on this:

- After a Session is ended from the host the terminal is left wrong in a different way for each method (alternate screen, `isig` off, a stray terminal reply at the prompt), so `brig` restores it either way.
- `sbx run` exits with status 1 however the Session ended, so `brig` cannot read a crash from the status alone. [Sandbox reuse](16-sandbox-reuse.md) has `brig` give up after repeated quick exits.
- `sbx stop` takes the `sandbox-<name>` git remote out of the registered checkout until the next start. [Getting work out](09-getting-work-out.md) has the Coordinator fetch from it when a Stage move arrives.

## Answer

Settled with the Operator in one round; every recommendation was accepted as put. No term changes in `GLOSSARY.md`. [The Session ADR](../../../docs/adr/0009-one-session-per-task-looped-from-the-host-side.md) now states how a Session is ended; no new ADR.

### Ending a Session from the host side

- **Two steps, always both, in this order.**
  1. Stop Claude inside: `sbx exec <sandbox> pkill -TERM -x claude`, then wait up to 5 seconds for `sbx run` to return.
  2. `sbx stop <sandbox>`, whether or not step 1 worked.
- **Why step 1.** It is the gentle end, and it sends the usage counters Claude had not yet sent, which keeps every option in [Usage accounting](29-usage-accounting.md) open.
- **Why step 2.** Every newly claimed Task then starts with no process left from the last one. Whether a background process survives the `pkill` was not tested, and with the stop it does not matter.
- **Accepted costs.** 3 to 4 seconds at the start of each Task, and a shell the Operator has open in that Sandbox is closed with it.
- **The git remote.** `sbx stop` takes `sandbox-<name>` out of the registered checkout until the next start. That is harmless: the Coordinator fetches only when a Worker reports a Stage, and a Worker that reports is in a running Sandbox. What the Operator reviews was fetched into the registered checkout already.
- **In the loop** `brig worker open --loop` runs the two steps when the Coordinator shows the Worker no longer holds a Task, restores the terminal, and waits again. A Session that dies while its Task is held is started again with no stop.

### A Claude left behind, and two opens of one Worker

These hold for `brig worker open <name>` with or without `--loop`.

- **One open per Worker.** It holds a lock for that Worker while it runs. A second `brig worker open` of the same Worker is refused with a message that says it is already open.
- **Before starting a Session**, if the Sandbox is running, it ends whatever is in it with the two steps above. Because of the lock, a Claude found there can only be one left behind.
- **On its own way out.** When `brig worker open` is ended by a signal, such as a closed pane, it runs the same two steps as a best effort. Closing a pane therefore stops the Worker at once. A `brig` that was killed outright, or a crashed machine, is covered by the check before the next Session.
- **A held Task is never lost by any of this.** The next Session resumes it.

### The network rule for `api.linear.app`

- **The Operator adds it once, globally**: `sbx policy allow network api.linear.app:443`, a setup step beside storing the per-team keys. Brig never changes sbx's global policy.
- **Why global.** The keys are already global and Brig does not touch them, so the rule has the same owner and the same scope. Every Sandbox on the machine can then reach Linear, but every Sandbox already carries the key placeholders.
- **`brig task add` warns, for a Linear Ticket, in two cases**: no stored secret has the team's variable name (decided in [Worker provisioning](10-worker-provisioning.md)), and sbx's policy does not allow `api.linear.app`. It warns and does not refuse.
- **Accepted gap.** A key stored after a Worker was made does not reach that Worker, and the warning cannot see this. The Worker says it is stuck and names the missing variable; the cure is `brig worker recreate`.

### What the reset deletes besides the clone's own state

Two additions to the fixed reset `brig-worker` runs at the start of every newly claimed Task ([Sandbox reuse](16-sandbox-reuse.md)).

- **Claude's memory directories**, `~/.claude/projects/*/memory/`. With auto-memory off nothing loads them, but a Session asked to remember found the directory by itself, and one asked to recall would find it the same way. This is the one named exception to "everything outside the clone stays".
- **Transcripts stay.** Nothing prompts a Session to read them, the Operator may want them when a Task went wrong, and Usage accounting may still choose to read them.
- **`gh stack`'s state**: `.git/gh-stack` and its two lock files, deleted with the branches. Otherwise a Task that reuses a branch name is refused by `gh stack init`.

### Rules confirmed from GitHub hand-in trial

- **The skill pushes a stack with `git push --atomic`**, so a refused layer does not leave the layers below it on `origin`.
- **Before the Verdict the skill uses `gh stack rebase --no-trunk`** or plain git, never plain `gh stack rebase`, which would move a Task onto a newer `main` in the middle of its work.
- **`brig worker add` sets `rerere.enabled`** in the Sandbox's global git config, beside the HTTPS rewrite, where the reset never touches it.

### Details filled in while writing this up

Not put to the Operator as questions; each follows from the answers above.

- A Worker with no Repository has no clone, so `rerere.enabled` and the `gh stack` deletion do not apply to it. The memory deletion does.
- If `sbx stop` itself fails, `brig worker open` exits with the error and starts no Session.
- `brig worker open` without `--loop` ends nothing when the Operator leaves Claude in the ordinary way: the Sandbox stops by itself 30 seconds later, as today.

### Facts found during this ticket

From `sbx` v0.57.0's help text; nothing was run against a Sandbox.

- `sbx policy check` answers whether policy allows a given access, and `sbx policy ls --json` lists the rules, so `brig task add` can test for the Linear rule.
- `sbx policy allow network` is global unless `--sandbox` is given. A rule may also be narrowed by HTTP method and path, which is not used here.
- `sbx secret ls` lists stored secrets and takes `--global`.

### Considered and dropped

- **`pkill` alone.** Faster by 3 seconds, but a process a Session left running would carry into the next Task.
- **`sbx stop` alone.** Loses up to 60 seconds of usage counters.
- **`brig worker add` adding the Linear rule for each Sandbox.** Brig would need a setting that says Linear is in use, and Workers made before it was switched on would have to be recreated.
- **Leaving stale memory files**, as part of "everything outside the clone stays".
- **Deleting transcripts with the memory.**

### Passed to other tickets

- **[Sandbox reuse](16-sandbox-reuse.md)** and **[Worker provisioning](10-worker-provisioning.md)** (resolved, comments added).
- **[Usage accounting](29-usage-accounting.md)** (open, comment added): the last counters are sent at every ordinary end of a Session.
- **The host CLI and the Lead's skills** (map, not yet specified): the two-step end, the lock on `brig worker open`, the second `brig task add` warning for Linear, the Linear setup step, and the skill's `--atomic` and `--no-trunk` rules.

## Comments

- **From [GitHub hand-in trial](23-github-hand-in-trial.md)**, run on 2026-12-28. Four small rules follow from that trial and can be confirmed here with the rest.
  - **The reset deletes `gh stack`'s state.** `.git/gh-stack` and its two lock files survive the deletion of the branches, and a later Task that reuses a branch name (one that updates an earlier pull request) is then refused by `gh stack init`. It sits beside the stale memory files above: one more thing for `brig-worker` to delete when it resets the clone.
  - **The skill pushes a stack with `git push --atomic`.** Otherwise a refused layer (a workflow file, a pre-receive rule) leaves the layers below it on `origin`.
  - **Before the Verdict the skill uses `gh stack rebase --no-trunk`** or plain git. Plain `gh stack rebase` fetches `origin` and rebases the stack onto a newer `main` in the middle of a Task.
  - **`rerere.enabled` is set when the Worker is made.** Under Claude Code's Bash tool `gh stack` never asks about it and leaves it off.
- **From [Usage trial](27-usage-trial.md)**, run on 2026-12-28. One more fact for the choice of how the host side ends a Session, if usage is counted from Claude Code's export ([Usage accounting](29-usage-accounting.md)). Stopping Claude inside with `pkill -TERM` sends the token counters it had not yet sent, within 0.2 seconds. `sbx stop` loses them: up to 60 seconds of counters and up to 5 seconds of per-request events.
- **From [Coordinator interface: host half](32-coordinator-interface-host-half.md).** The lock `brig worker open` holds is a call held on the Coordinator, not a lock file. A second holder for the same Worker is refused, and the board and `brig worker list` can say whether a Worker has no pane, an open pane, or a loop. `brig worker open` therefore needs the Coordinator to be running.

- **From [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md).** The reset leaves the Sandbox's Claude settings file alone, so an effort or model the Operator set in a pane stays for that Worker's later Tasks. `brig worker recreate` gives a clean file.
